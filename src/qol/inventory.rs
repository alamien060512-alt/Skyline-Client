//! Java-style inventory ergonomics on a 36-slot inventory plus offhand.

use serde::{Deserialize, Serialize};

pub const MAX_STACK: u8 = 64;
pub const HOTBAR: usize = 9;
pub const SIZE: usize = 36;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemStack {
    pub name: String,
    pub count: u8,
    /// `(used, max)` for tools and armour.
    #[serde(default)]
    pub damage: Option<(u16, u16)>,
}
impl ItemStack {
    pub fn new(name: &str, count: u8) -> Self {
        Self { name: name.into(), count, damage: None }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inventory {
    pub slots: Vec<Option<ItemStack>>,
    pub offhand: Option<ItemStack>,
    pub armor: Vec<Option<ItemStack>>,
    pub selected: usize,
    #[serde(skip)]
    pub cursor: Option<ItemStack>,
}

impl Default for Inventory {
    fn default() -> Self {
        Self { slots: vec![None; SIZE], offhand: None, armor: vec![None; 4], selected: 0, cursor: None }
    }
}

impl Inventory {
    /// Repairs data loaded from disk.
    pub fn normalize(&mut self) {
        self.slots.resize(SIZE, None);
        self.armor.resize(4, None);
        self.selected = self.selected.min(HOTBAR - 1);
    }

    pub fn starter() -> Self {
        let mut inv = Self::default();
        for (i, n) in ["grass_block", "stone", "oak_planks", "oak_log", "glass", "torch", "oak_slab", "oak_stairs", "glowstone"].iter().enumerate() {
            inv.slots[i] = Some(ItemStack::new(&format!("minecraft:{n}"), MAX_STACK));
        }
        inv
    }

    pub fn held(&self) -> Option<&ItemStack> {
        self.slots[self.selected].as_ref()
    }

    /// Adds as much as fits, returning the leftover count.
    pub fn add(&mut self, name: &str, mut count: u8) -> u8 {
        for s in self.slots.iter_mut().flatten().filter(|s| s.name == name && s.damage.is_none()) {
            let n = count.min(MAX_STACK - s.count.min(MAX_STACK));
            s.count += n;
            count -= n;
        }
        for s in self.slots.iter_mut().filter(|s| s.is_none()) {
            if count == 0 {
                break;
            }
            let n = count.min(MAX_STACK);
            *s = Some(ItemStack::new(name, n));
            count -= n;
        }
        count
    }

    pub fn consume_held(&mut self) {
        let slot = &mut self.slots[self.selected];
        if let Some(s) = slot {
            s.count -= 1;
            if s.count == 0 {
                *slot = None;
            }
        }
    }

    /// `Q` / `Ctrl+Q`.
    pub fn drop_held(&mut self, whole: bool) -> Option<ItemStack> {
        let slot = &mut self.slots[self.selected];
        let s = slot.as_mut()?;
        if whole || s.count == 1 {
            return slot.take();
        }
        s.count -= 1;
        Some(ItemStack { count: 1, ..s.clone() })
    }

    /// `F`.
    pub fn swap_offhand(&mut self, slot: usize) {
        std::mem::swap(&mut self.slots[slot], &mut self.offhand);
    }

    /// Number key over a slot: swap with that hotbar slot.
    pub fn swap_hotbar(&mut self, hovered: usize, key: usize) {
        self.slots.swap(hovered, key);
    }

    /// Shift-click: move between hotbar and main storage, filling partial stacks first.
    pub fn quick_move(&mut self, from: usize) {
        let Some(mut stack) = self.slots[from].take() else { return };
        let range = if from < HOTBAR { HOTBAR..SIZE } else { 0..HOTBAR };
        for i in range.clone() {
            if let Some(s) = &mut self.slots[i]
                && s.name == stack.name
                && s.damage.is_none()
                && stack.damage.is_none()
            {
                let n = stack.count.min(MAX_STACK - s.count.min(MAX_STACK));
                s.count += n;
                stack.count -= n;
            }
        }
        if stack.count > 0 {
            let free = range.into_iter().find(|i| self.slots[*i].is_none()).unwrap_or(from);
            self.slots[free] = Some(stack);
        }
    }

    pub fn click(&mut self, slot: usize, right: bool) {
        let target = &mut self.slots[slot];
        match (&mut self.cursor, target.as_mut()) {
            (Some(c), Some(t)) if c.name == t.name && t.damage.is_none() => {
                let n = if right { 1 } else { c.count }.min(MAX_STACK - t.count.min(MAX_STACK));
                t.count += n;
                c.count -= n;
                if c.count == 0 {
                    self.cursor = None;
                }
            }
            (Some(c), None) if right && c.count > 1 => {
                c.count -= 1;
                *target = Some(ItemStack { count: 1, ..c.clone() });
            }
            (None, Some(t)) if right && t.count > 1 => {
                let half = t.count.div_ceil(2);
                t.count -= half;
                self.cursor = Some(ItemStack { count: half, ..t.clone() });
            }
            _ => std::mem::swap(&mut self.cursor, target),
        }
    }

    /// Middle click: select the block, pulling it from storage or creating it in creative mode.
    pub fn pick(&mut self, name: &str, creative: bool) {
        let at = self.slots.iter().position(|s| s.as_ref().is_some_and(|s| s.name == name));
        match at {
            Some(i) if i < HOTBAR => self.selected = i,
            Some(i) => self.slots.swap(i, self.selected),
            None if creative => {
                let free = (0..HOTBAR).find(|i| self.slots[*i].is_none()).unwrap_or(self.selected);
                self.slots[free] = Some(ItemStack::new(name, MAX_STACK));
                self.selected = free;
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moves_conserve_items() {
        let mut inv = Inventory::default();
        assert_eq!(inv.add("a", 100), 0);
        inv.quick_move(0);
        assert_eq!(inv.slots[0], None);
        assert_eq!(inv.slots[9].as_ref().unwrap().count, 64);
        inv.click(9, true);
        assert_eq!(inv.cursor.as_ref().unwrap().count, 32);
        inv.click(20, false);
        inv.quick_move(9);
        let total: u32 = inv.slots.iter().flatten().map(|s| u32::from(s.count)).sum();
        assert_eq!(total, 100);
        inv.swap_offhand(1);
        assert!(inv.offhand.is_some());
    }

    #[test]
    fn full_inventory_reports_leftover() {
        let mut inv = Inventory::default();
        inv.slots.iter_mut().for_each(|s| *s = Some(ItemStack::new("x", 64)));
        assert_eq!(inv.add("y", 5), 5);
    }
}
