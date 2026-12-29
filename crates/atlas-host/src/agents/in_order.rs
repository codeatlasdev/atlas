//! A small map that keeps the order its keys arrived in, for the prompts that wait for a person: every client shows the
//! oldest one, and it must be the same one each time it asks.

/// There are a handful of entries at a time, so a scan is cheaper than an index beside the order.
pub(super) struct InOrder<V>(Vec<(String, V)>);

impl<V> Default for InOrder<V> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<V> InOrder<V> {
    fn at(&self, key: &str) -> Option<usize> {
        self.0.iter().position(|(k, _)| k == key)
    }

    pub(super) fn get(&self, key: &str) -> Option<&V> {
        self.at(key).map(|i| &self.0[i].1)
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut V> {
        self.at(key).map(|i| &mut self.0[i].1)
    }

    /// A key that is already there keeps its place; its old value is given back.
    pub(super) fn insert(&mut self, key: String, value: V) -> Option<V> {
        match self.get_mut(&key) {
            Some(held) => Some(std::mem::replace(held, value)),
            None => {
                self.0.push((key, value));
                None
            }
        }
    }

    pub(super) fn remove(&mut self, key: &str) -> Option<V> {
        self.at(key).map(|i| self.0.remove(i).1)
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&String, &V)> {
        self.0.iter().map(|(k, v)| (k, v))
    }

    /// The values, oldest first.
    pub(super) fn values(&self) -> impl Iterator<Item = &V> {
        self.0.iter().map(|(_, v)| v)
    }
}
