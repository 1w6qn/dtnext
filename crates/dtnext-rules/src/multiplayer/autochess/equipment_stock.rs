pub(super) const COPIES_PER_EQUIPMENT: usize = 10;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct EquipmentStock([usize; 3]);

impl EquipmentStock {
    pub(super) fn include(&mut self, chess_id: &str) {
        if let Some((family, copies)) = equipment_copies(chess_id) {
            self.0[family] += copies;
        }
    }

    pub(super) fn release(&mut self, chess_id: &str) {
        if let Some((family, copies)) = equipment_copies(chess_id) {
            self.0[family] = self.0[family].saturating_sub(copies);
        }
    }

    pub(super) fn weight(&self, chess_id: &str) -> usize {
        let Some((family, copies)) = equipment_copies(chess_id) else {
            return COPIES_PER_EQUIPMENT;
        };
        COPIES_PER_EQUIPMENT.saturating_sub(self.0[family]) / copies
    }
}

fn equipment_copies(chess_id: &str) -> Option<(usize, usize)> {
    match chess_id {
        "chess_item_2_10_e_a" => Some((0, 1)),
        "chess_item_2_10_e_b" => Some((0, 2)),
        "chess_item_1_04_e_a" => Some((1, 1)),
        "chess_item_1_04_e_b" => Some((1, 2)),
        "chess_item_3_02_e_a" => Some((2, 1)),
        "chess_item_3_02_e_b" => Some((2, 2)),
        _ => None,
    }
}
