use super::*;

const FEET: [i32; 3] = [10, 64, 10];

/// Runs a command in a world of stone below y = 64 that is loaded from x = 0 east.
fn run(tools: &mut SchematicTools, line: &str) -> Vec<String> {
    let arguments = command::arguments(line).unwrap();
    tools.run(arguments, FEET, &mut |_, [x, y, _]| {
        (x >= 0).then(|| BlockState::parse(if y < 64 { "stone" } else { "air" }).unwrap())
    })
}

fn wait(tools: &mut SchematicTools) -> String {
    let mut line = None;
    test_time::eventually("the file task finishes", || {
        line = tools.finish_task(FEET);
        line.is_some()
    });
    line.unwrap()
}

#[test]
fn an_area_saves_loads_moves_and_unloads() {
    let root = tempfile::tempdir().unwrap();
    let mut tools = SchematicTools::new(root.path().join("schematics"));
    assert!(run(&mut tools, ".schem save floor")[0].starts_with("Pick both corners"));
    run(&mut tools, ".schem pos1 3 64 0");
    run(&mut tools, ".schem pos2 0 63 1");
    assert_eq!(run(&mut tools, ".schem save floor"), ["Saving floor"]);
    assert!(wait(&mut tools).starts_with("Saved "));

    assert_eq!(run(&mut tools, ".schem list"), ["floor.litematic"]);
    run(&mut tools, ".schem load floor");
    assert_eq!(wait(&mut tools), "Loaded floor (4 x 2 x 2) at your feet");
    assert_eq!(run(&mut tools, ".schem materials"), ["8 x stone"]);
    let placement = |tools: &SchematicTools| tools.loaded.as_ref().unwrap().placed.placement();
    assert_eq!(placement(&tools).origin, FEET);
    run(&mut tools, ".schem move 1 2 3");
    run(&mut tools, ".schem rotate");
    assert_eq!(placement(&tools).origin, [1, 2, 3]);
    assert_eq!(placement(&tools).rotation.degrees(), 90);
    run(&mut tools, ".schem unload");
    assert_eq!(run(&mut tools, ".schem here"), ["No schematic is loaded"]);
}

#[test]
fn saving_refuses_unloaded_and_oversized_areas() {
    let root = tempfile::tempdir().unwrap();
    let mut tools = SchematicTools::new(root.path().to_owned());
    run(&mut tools, ".schem pos1 -1 0 0");
    run(&mut tools, ".schem pos2 1 0 0");
    assert!(run(&mut tools, ".schem save a")[0].contains("not loaded"));
    run(&mut tools, ".schem pos2 2147483647 2147483647 0");
    run(&mut tools, ".schem pos1 -2147483648 -2147483648 0");
    assert!(run(&mut tools, ".schem save a")[0].contains("more than"));
    assert!(run(&mut tools, ".schem save ../a")[0].contains("letters"));
    assert!(tools.task.is_none());
}

#[test]
fn only_schematic_commands_are_taken_from_chat() {
    let mut tools = SchematicTools::new(PathBuf::new());
    assert!(!tools.take_command("hello .schem"));
    assert!(tools.take_command(".schem list"));
    assert_eq!(tools.commands, ["list"]);
}

/// Presses on the Schematics tab load by the shown list and report on the tab.
#[test]
fn the_tab_loads_a_listed_file_and_counts_what_is_carried() {
    use launcher::schematics::Action;
    let root = tempfile::tempdir().unwrap();
    let mut tools = SchematicTools::new(root.path().join("schematics"));
    run(&mut tools, ".schem pos1 0 63 0");
    run(&mut tools, ".schem pos2 2 63 0");
    run(&mut tools, ".schem save floor");
    wait(&mut tools);
    let shown = |tools: &SchematicTools| {
        let carried = [("minecraft:stone".to_owned(), 2)].into();
        menu::snapshot(tools, &carried, Default::default())
    };
    let before = shown(&tools);
    let index = before
        .files
        .iter()
        .position(|name| name == "floor.litematic")
        .unwrap();
    assert!(menu::command(Action::Load(before.files.len()), &before).is_none());
    let load = menu::command(Action::Load(index), &before).unwrap();
    let answer = tools.apply(load, FEET, &mut |_, _| None);
    tools.panel.report(&answer);
    assert!(shown(&tools).busy);
    assert_eq!(shown(&tools).message, "Loading floor.litematic");
    wait(&mut tools);
    let placed = shown(&tools).placed.unwrap();
    assert_eq!((placed.origin, placed.degrees), (FEET, 0));
    assert_eq!(
        (placed.materials[0].carried, placed.materials[0].needed),
        (2, 3)
    );
}
