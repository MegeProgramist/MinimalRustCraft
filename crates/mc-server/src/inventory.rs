//! Server-authoritative player inventory for Java 26.3 window id 0.

use mc_proto_java::play::ItemStack;

pub const PLAYER_INVENTORY_SLOTS: usize = 46;
pub const HOTBAR_START: usize = 36;
pub const HOTBAR_SLOTS: usize = 9;
pub const OFFHAND_SLOT: usize = 45;
pub const MAX_STACK_SIZE: i32 = 64;

#[derive(Debug, Clone)]
pub struct Inventory {
    slots: [Option<ItemStack>; PLAYER_INVENTORY_SLOTS],
    selected_hotbar: usize,
}

impl Default for Inventory {
    fn default() -> Self {
        Self::new()
    }
}

impl Inventory {
    pub fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
            selected_hotbar: 0,
        }
    }

    pub fn slots(&self) -> &[Option<ItemStack>] {
        &self.slots
    }

    pub fn slot(&self, index: usize) -> Option<ItemStack> {
        self.slots.get(index).copied().flatten()
    }

    pub fn set_slot(&mut self, index: usize, item: Option<ItemStack>) {
        if index < PLAYER_INVENTORY_SLOTS {
            self.slots[index] = item.filter(|stack| stack.count > 0 && stack.item_id > 0);
        }
    }

    pub fn selected_hotbar(&self) -> usize {
        self.selected_hotbar
    }

    pub fn set_selected(&mut self, slot: i16) {
        if (0..HOTBAR_SLOTS as i16).contains(&slot) {
            self.selected_hotbar = slot as usize;
        }
    }

    /// Window slot index used by a hand: main hand uses selected hotbar slot,
    /// offhand uses slot 45.
    pub fn hand_slot(&self, hand: i32) -> Option<usize> {
        match hand {
            0 => Some(HOTBAR_START + self.selected_hotbar),
            1 => Some(OFFHAND_SLOT),
            _ => None,
        }
    }

    fn storage_order() -> impl Iterator<Item = usize> {
        (HOTBAR_START..HOTBAR_START + HOTBAR_SLOTS).chain(9..HOTBAR_START)
    }

    pub fn can_add(&self, item_id: i32, count: i32) -> bool {
        if item_id <= 0 || count <= 0 {
            return false;
        }
        let mut capacity = 0i64;
        for index in Self::storage_order() {
            match self.slots[index] {
                Some(stack) if stack.item_id == item_id => {
                    capacity += i64::from((MAX_STACK_SIZE - stack.count).max(0));
                }
                None => capacity += i64::from(MAX_STACK_SIZE),
                _ => {}
            }
        }
        capacity >= i64::from(count)
    }

    /// Insert an item stack into hotbar/main inventory slots, stacking with
    /// existing equal items first. Returns the changed window slot indices.
    pub fn add_item(&mut self, item_id: i32, count: i32) -> Vec<usize> {
        if item_id <= 0 || count <= 0 {
            return Vec::new();
        }
        let mut remaining = count;
        let mut changed = Vec::new();
        // Merge into existing stacks first (hotbar prioritized).
        for index in Self::storage_order() {
            if remaining == 0 {
                break;
            }
            if let Some(stack) = self.slots[index].as_mut() {
                if stack.item_id == item_id && stack.count < MAX_STACK_SIZE {
                    let room = MAX_STACK_SIZE - stack.count;
                    let moved = room.min(remaining);
                    stack.count += moved;
                    remaining -= moved;
                    changed.push(index);
                }
            }
        }
        // Then fill empty slots.
        for index in Self::storage_order() {
            if remaining == 0 {
                break;
            }
            if self.slots[index].is_none() {
                let moved = MAX_STACK_SIZE.min(remaining);
                self.slots[index] = Some(ItemStack {
                    item_id,
                    count: moved,
                });
                remaining -= moved;
                changed.push(index);
            }
        }
        changed
    }

    /// Remove up to `count` items from `index`; returns the removed stack.
    pub fn take_from_slot(&mut self, index: usize, count: i32) -> Option<ItemStack> {
        if count <= 0 {
            return None;
        }
        let slot = self.slots.get_mut(index)?;
        let stack = slot.as_mut()?;
        let moved = stack.count.min(count);
        if moved <= 0 {
            return None;
        }
        let removed = ItemStack {
            item_id: stack.item_id,
            count: moved,
        };
        stack.count -= moved;
        if stack.count <= 0 {
            *slot = None;
        }
        Some(removed)
    }

    /// Remove one item from `index`; returns the resulting slot contents.
    pub fn consume_one(&mut self, index: usize) -> Option<ItemStack> {
        let _ = self.take_from_slot(index, 1);
        self.slot(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pickup_fills_hotbar_and_stacks() {
        let mut inv = Inventory::new();
        assert!(inv.can_add(55, 64));
        let changed = inv.add_item(55, 1);
        assert_eq!(changed, vec![HOTBAR_START]);
        assert_eq!(
            inv.slot(HOTBAR_START),
            Some(ItemStack {
                item_id: 55,
                count: 1
            })
        );
        let changed = inv.add_item(55, 2);
        assert_eq!(changed, vec![HOTBAR_START]);
        assert_eq!(inv.slot(HOTBAR_START).unwrap().count, 3);
        let changed = inv.add_item(1, 1);
        assert_eq!(changed, vec![HOTBAR_START + 1]);
    }

    #[test]
    fn selected_slot_and_consumption() {
        let mut inv = Inventory::new();
        inv.set_selected(2);
        assert_eq!(inv.hand_slot(0), Some(HOTBAR_START + 2));
        assert_eq!(inv.hand_slot(1), Some(OFFHAND_SLOT));
        inv.add_item(55, 1);
        // The first item landed in slot 36, not the selected slot 38.
        assert!(inv.slot(HOTBAR_START).is_some());
        inv.set_slot(
            HOTBAR_START + 2,
            Some(ItemStack {
                item_id: 55,
                count: 1,
            }),
        );
        assert_eq!(
            inv.consume_one(HOTBAR_START + 2),
            None,
            "consuming last item empties the slot"
        );
    }

    #[test]
    fn full_inventory_rejects_new_items() {
        let mut inv = Inventory::new();
        for index in Inventory::storage_order() {
            inv.set_slot(
                index,
                Some(ItemStack {
                    item_id: 55,
                    count: MAX_STACK_SIZE,
                }),
            );
        }
        assert!(!inv.can_add(55, 1));
        assert!(!inv.can_add(1, 1));
        assert!(inv.add_item(55, 1).is_empty());
    }
}
