//! The `{i}` of `net.{i}` / `gpu.{i}`. Favorites and alerts are saved by sensor id, so a device keeps its number across
//! hardware refreshes and the number of a vanished one is not handed to another. In memory only: the first enumeration
//! after start numbers devices in enumeration order.

pub struct DeviceKey {
    /// This very device.
    pub id: String,
    /// Recognises it when it comes back under another `id` (re-created VPN adapter, GPU moved to another bus).
    pub model: String,
}

/// Position = number.
pub struct Slots(Vec<DeviceKey>);

impl Slots {
    pub const fn new() -> Self {
        Slots(Vec::new())
    }

    /// Numbers for all the devices of one enumeration, in the same order.
    pub fn assign(&mut self, found: Vec<DeviceKey>) -> Vec<usize> {
        let mut taken = vec![false; self.0.len()];
        // Exact matches first, so that a newcomer cannot take the slot of a device listed after it.
        let exact: Vec<Option<usize>> = found
            .iter()
            .map(|k| {
                let i = (0..taken.len()).find(|&i| !taken[i] && self.0[i].id == k.id)?;
                taken[i] = true;
                Some(i)
            })
            .collect();
        found
            .into_iter()
            .zip(exact)
            .map(|(key, exact)| {
                let i = exact.or_else(|| (0..taken.len()).find(|&i| !taken[i] && self.0[i].model == key.model));
                match i {
                    Some(i) => {
                        taken[i] = true;
                        self.0[i] = key;
                        i
                    }
                    None => {
                        taken.push(true);
                        self.0.push(key);
                        self.0.len() - 1
                    }
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(list: &[(&str, &str)]) -> Vec<DeviceKey> {
        list.iter().map(|&(id, model)| DeviceKey { id: id.into(), model: model.into() }).collect()
    }

    #[test]
    fn numbers_survive_vanishing_and_reordering() {
        let mut s = Slots::new();
        assert_eq!(s.assign(keys(&[("a", "A"), ("b", "B"), ("c", "C")])), [0, 1, 2]);
        assert_eq!(s.assign(keys(&[("c", "C")])), [2]);
        // A newcomer does not inherit a vanished number; the old devices get theirs back.
        assert_eq!(s.assign(keys(&[("d", "D"), ("c", "C")])), [3, 2]);
        assert_eq!(s.assign(keys(&[("b", "B"), ("a", "A"), ("c", "C"), ("d", "D")])), [1, 0, 2, 3]);
    }

    #[test]
    fn a_recreated_device_reuses_its_number() {
        let mut s = Slots::new();
        assert_eq!(s.assign(keys(&[("eth", "E"), ("vpn-1", "V")])), [0, 1]);
        for n in 2..50 {
            let id = format!("vpn-{n}");
            assert_eq!(s.assign(keys(&[("eth", "E"), (&id, "V")])), [0, 1]);
        }
        // Two of one model: the one still there is matched by id, whatever the order.
        assert_eq!(s.assign(keys(&[("twin", "V"), ("vpn-49", "V")])), [2, 1]);
    }
}
