//! Searches and downloads on their own threads, so neither holds up frames or pack edits.

use super::worker::Command;
use crossbeam_channel::{Receiver, Sender};
use launcher::global_resources::{Action, Found, Online};
use launcher_host::pack_catalog::{self, Source};
use std::path::PathBuf;

enum Done {
    Found(anyhow::Result<Vec<Found>>),
    Fetched(anyhow::Result<Download>),
}

/// A downloaded pack in a folder that lasts until it is imported.
pub(super) struct Download {
    pub _folder: tempfile::TempDir,
    pub file: PathBuf,
}

/// The online pack list and its one running request.
#[derive(Default)]
pub(super) struct Catalog {
    pub view: Online,
    running: Option<Receiver<Done>>,
}

impl Catalog {
    /// Handles the online actions, reading `query` as typed; `false` leaves the action to the
    /// pack worker.
    pub fn act(&mut self, action: Action, query: &str) -> bool {
        match action {
            Action::EditOnlineQuery => {}
            Action::ToggleOnline => {
                self.view.expanded = !self.view.expanded;
                if self.view.expanded && self.view.found.is_empty() {
                    self.search(query);
                }
            }
            Action::SearchOnline => self.search(query),
            Action::Download(index) => {
                if let Some(pack) = self.view.found.get(index) {
                    let (source, title) = (Source::Project(pack.project.clone()), &pack.title);
                    let message = format!("Downloading {title}…");
                    self.fetch(source, message);
                }
            }
            _ => return false,
        }
        true
    }

    fn search(&mut self, query: &str) {
        let query = query.trim().to_owned();
        if let Some(source) = Source::link(&query) {
            self.fetch(source, "Downloading the linked pack…".to_owned());
            return;
        }
        self.start("Searching Modrinth…".to_owned(), move || {
            Done::Found(pack_catalog::search(&query))
        });
    }

    fn fetch(&mut self, source: Source, message: String) {
        self.start(message, move || {
            Done::Fetched(tempfile::tempdir().map_err(Into::into).and_then(|folder| {
                let file = pack_catalog::fetch(&source, folder.path())?;
                Ok(Download {
                    _folder: folder,
                    file,
                })
            }))
        });
    }

    /// Runs `work` unless a request is still running.
    fn start(&mut self, message: String, work: impl FnOnce() -> Done + Send + 'static) {
        if self.running.is_some() {
            return;
        }
        let (sender, receiver): (Sender<Done>, _) = crossbeam_channel::bounded(1);
        std::thread::spawn(move || {
            let _ = sender.send(work());
        });
        self.running = Some(receiver);
        self.view.busy = true;
        self.view.message = message;
    }

    /// Takes a finished request: whether the view changed, and the import it asks for.
    pub fn poll(&mut self) -> (bool, Option<Command>) {
        use crossbeam_channel::TryRecvError;
        let done = match self.running.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return (false, None),
            Some(Err(TryRecvError::Disconnected)) => {
                Done::Fetched(Err(anyhow::anyhow!("The request stopped unexpectedly")))
            }
            Some(Ok(done)) => done,
        };
        self.running = None;
        self.view.busy = false;
        let (message, import) = match done {
            Done::Found(Ok(found)) => {
                let message = if found.is_empty() {
                    "No packs match that search."
                } else {
                    ""
                };
                self.view.found = found;
                (message.to_owned(), None)
            }
            Done::Fetched(Ok(download)) => (
                "Downloaded. It is under My packs.".to_owned(),
                Some(Command::Downloaded(download)),
            ),
            Done::Found(Err(error)) | Done::Fetched(Err(error)) => {
                (format!("Modrinth request failed: {error:#}"), None)
            }
        };
        self.view.message = message;
        (true, import)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `work` as the catalog's request and waits for it.
    fn finish(
        catalog: &mut Catalog,
        work: impl FnOnce() -> Done + Send + 'static,
    ) -> Option<Command> {
        catalog.start("Working".to_owned(), work);
        assert!(catalog.view.busy);
        let mut import = None;
        test_time::eventually("the request to finish", || {
            let (changed, command) = catalog.poll();
            import = command;
            changed
        });
        assert!(!catalog.view.busy);
        import
    }

    fn pack(title: &str) -> Found {
        Found {
            project: "AABBCCDD".to_owned(),
            title: title.to_owned(),
            author: "Sam".to_owned(),
            summary: String::new(),
            downloads: 1,
        }
    }

    #[test]
    fn results_replace_the_list_and_a_failure_keeps_it() {
        let mut catalog = Catalog::default();
        assert!(
            !catalog.act(Action::Import, ""),
            "pack actions pass through"
        );
        assert!(finish(&mut catalog, || Done::Found(Ok(vec![pack("Bones")]))).is_none());
        assert_eq!(catalog.view.found.len(), 1);
        finish(&mut catalog, || {
            Done::Found(Err(anyhow::anyhow!("offline")))
        });
        assert!(catalog.view.message.contains("offline"));
        assert_eq!(catalog.view.found.len(), 1);
        finish(&mut catalog, || Done::Found(Ok(Vec::new())));
        assert!(catalog.view.message.contains("No packs"));
        assert!(!catalog.poll().0);
    }

    #[test]
    fn a_download_is_handed_to_the_import_and_a_second_request_waits() {
        let mut catalog = Catalog::default();
        let (hold, held) = crossbeam_channel::bounded::<()>(1);
        catalog.start("First".to_owned(), move || {
            let _ = held.recv();
            Done::Found(Ok(Vec::new()))
        });
        catalog.act(Action::SearchOnline, "bones");
        assert_eq!(catalog.view.message, "First");
        drop(hold);
        test_time::eventually("the first request", || catalog.poll().0);

        let import = finish(&mut catalog, || {
            let folder = tempfile::tempdir().unwrap();
            let file = folder.path().join("Pack.zip");
            std::fs::write(&file, b"pack").unwrap();
            Done::Fetched(Ok(Download {
                _folder: folder,
                file,
            }))
        });
        let Some(Command::Downloaded(download)) = import else {
            panic!("a download is imported");
        };
        assert_eq!(std::fs::read(&download.file).unwrap(), b"pack");
    }
}
