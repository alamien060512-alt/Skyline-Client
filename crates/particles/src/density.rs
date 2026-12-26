//! How often a one-shot burst repeats.

/// The burst multiplier; fractions accumulate so half density spawns every second burst.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Density {
    pub(crate) scale: f32,
    owed: f32,
}

impl Default for Density {
    fn default() -> Self {
        Self {
            scale: 1.0,
            owed: 0.0,
        }
    }
}

impl Density {
    /// How many times to spawn the next burst.
    pub(crate) fn take(&mut self) -> u32 {
        self.owed += self.scale;
        let count = self.owed.floor().max(0.0);
        self.owed -= count;
        count as u32
    }
}

#[cfg(test)]
mod tests {
    use super::Density;

    #[test]
    fn fractions_spread_over_bursts_and_one_is_native() {
        let bursts = |scale| {
            let mut density = Density {
                scale,
                ..Density::default()
            };
            std::array::from_fn(|_| density.take())
        };
        assert_eq!(bursts(1.0), [1, 1, 1, 1]);
        assert_eq!(bursts(0.0), [0; 4]);
        assert_eq!(bursts(0.5), [0, 1, 0, 1]);
        assert_eq!(bursts(2.5), [2, 3, 2, 3]);
    }
}
