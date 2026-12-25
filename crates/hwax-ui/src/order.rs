use super::*;

pub(crate) fn item_order_key<'a>(sensors: &'a [Sensor], item: &'a Item) -> &'a str {
    match item {
        Item::One(i) => &sensors[*i].d.id,
        Item::Series { key, .. } => key.as_str(),
    }
}

pub(crate) fn group_neighbors(view: &[Row], g: usize) -> (Option<usize>, Option<usize>) {
    let (mut prev, mut seen) = (None, false);
    for row in view {
        if let Row::Group { g: cur, .. } = *row {
            if seen {
                return (prev, Some(cur));
            }
            if cur == g {
                seen = true;
            } else {
                prev = Some(cur);
            }
        }
    }
    (prev, None)
}

pub(crate) fn item_neighbors(view: &[Row], g: usize, it: usize) -> (Option<usize>, Option<usize>) {
    let (mut prev, mut seen) = (None, false);
    for row in view {
        let cur_it = match *row {
            Row::Series { g: rg, it: rit, .. } if rg == g => Some(rit),
            Row::Sensor { g: rg, it: rit, depth: 0, .. } if rg == g => Some(rit),
            _ => None,
        };
        if let Some(cur) = cur_it {
            if seen {
                return (prev, Some(cur));
            }
            if cur == it {
                seen = true;
            } else {
                prev = Some(cur);
            }
        }
    }
    (prev, None)
}

impl App {
    pub(crate) fn apply_custom_order(&mut self) {
        model::apply_order(&mut self.groups, &self.prefs.group_order, |g| g.key.as_str());
        let sensors = &self.sensors;
        for g in &mut self.groups {
            if let Some(order) = self.prefs.item_order.get(&g.key) {
                if !order.is_empty() && g.items.len() >= 2 {
                    g.items.sort_by_key(|it| {
                        let k = item_order_key(sensors, it);
                        order.iter().position(|o| o == k).unwrap_or(usize::MAX)
                    });
                }
            }
        }
    }

    fn sort_groups_default(&mut self) {
        self.groups.sort_by(|a, b| {
            (a.cat.map_or(0u8, |c| model::category_rank(c) + 1), a.device.as_str())
                .cmp(&(b.cat.map_or(0u8, |c| model::category_rank(c) + 1), b.device.as_str()))
        });
    }

    fn sort_group_items_default(&mut self, group_key: &str) {
        if let Some(g) = self.groups.iter_mut().find(|g| g.key == group_key) {
            g.items.sort_by_key(|it| match it {
                Item::One(i) => *i,
                Item::Series { sensors, .. } => sensors.first().copied().unwrap_or(usize::MAX),
            });
        }
    }

    pub(crate) fn apply_move_group(&mut self, src: &str, dst: &str) -> bool {
        let cur: Vec<String> = self.groups.iter().map(|g| g.key.clone()).collect();
        if let Some(next) =
            model::reorder_keys_preserving(&cur, &self.prefs.group_order, src, dst, model::MAX_GROUP_ORDER)
        {
            self.prefs.group_order = next;
            self.apply_custom_order();
            true
        } else {
            false
        }
    }

    pub(crate) fn apply_move_item(&mut self, group_key: &str, src: &str, dst: &str) -> bool {
        if !self.prefs.item_order.contains_key(group_key)
            && self.prefs.item_order.len() >= model::MAX_ITEM_ORDER_GROUPS
        {
            return false;
        }
        let Some(g) = self.groups.iter().find(|g| g.key == group_key) else { return false };
        let cur: Vec<String> = g.items.iter().map(|it| item_order_key(&self.sensors, it).to_owned()).collect();
        let existing = self.prefs.item_order.get(group_key).map_or(&[][..], Vec::as_slice);
        if let Some(next) =
            model::reorder_keys_preserving(&cur, existing, src, dst, model::MAX_ITEM_ORDER_PER_GROUP)
        {
            self.prefs.item_order.insert(group_key.to_owned(), next);
            self.apply_custom_order();
            true
        } else {
            false
        }
    }

    pub(crate) fn move_group(&mut self, src: &str, dst: &str) {
        if self.apply_move_group(src, dst) {
            self.settle_flash = Some((DragKind::Group(src.to_owned()), Instant::now()));
            self.schedule_prefs_save();
        }
    }

    pub(crate) fn move_item(&mut self, group_key: &str, src: &str, dst: &str) {
        if self.apply_move_item(group_key, src, dst) {
            self.settle_flash = Some((
                DragKind::Item { group_key: group_key.to_owned(), item_key: src.to_owned() },
                Instant::now(),
            ));
            self.schedule_prefs_save();
        }
    }

    pub(crate) fn cancel_drag(&mut self, drag: DragState) {
        self.prefs.group_order = drag.orig_group_order;
        if self.prefs.group_order.is_empty() {
            self.sort_groups_default();
        }
        if let Some((gk, orig)) = drag.orig_item_order {
            if orig.is_empty() {
                self.prefs.item_order.remove(&gk);
                self.sort_group_items_default(&gk);
            } else {
                self.prefs.item_order.insert(gk, orig);
            }
        }
        self.apply_custom_order();
    }

    pub(crate) fn reset_group_order(&mut self) {
        self.prefs.group_order.clear();
        self.sort_groups_default();
        self.schedule_prefs_save();
    }

    pub(crate) fn reset_item_order(&mut self, group_key: &str) {
        if self.prefs.item_order.remove(group_key).is_some() {
            self.sort_group_items_default(group_key);
            self.schedule_prefs_save();
        }
    }
}
