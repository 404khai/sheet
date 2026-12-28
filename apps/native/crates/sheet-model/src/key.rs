//! Interned property and attribute names. A design repeats the same few hundred names
//! (`width`, `background-color`, `data-name`) across thousands of nodes; each distinct name
//! is allocated once per process and every node shares it.

use std::borrow::Borrow;
use std::collections::HashSet;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
use std::sync::{Arc, Mutex, OnceLock};

use serde::{Deserialize, Deserializer, Serialize, Serializer};

/// A shared, immutable name. Compares, orders and hashes as its text, so maps keyed by
/// [`Key`] are looked up with a `&str`. Keeping the length with the interned
/// text makes each declaration hold a single pointer.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key(Arc<String>);

fn table() -> &'static Mutex<HashSet<Key>> {
    static TABLE: OnceLock<Mutex<HashSet<Key>>> = OnceLock::new();
    TABLE.get_or_init(Default::default)
}

impl Key {
    /// The shared copy of `name`, allocating it the first time it is seen. Bounded so
    /// arbitrary or rejected imports cannot grow the process table without limit.
    pub fn new(name: &str) -> Key {
        const MAX_INTERNED: usize = 4096;
        const MAX_KEY_BYTES: usize = 128;
        let owned = || Key(Arc::new(name.to_owned()));
        if name.len() > MAX_KEY_BYTES { return owned(); }
        let Ok(mut set) = table().lock() else { return owned() };
        if let Some(shared) = set.get(name) {
            return shared.clone();
        }
        let shared = owned();
        if set.len() < MAX_INTERNED {
            set.insert(shared.clone());
        }
        shared
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Deref for Key {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for Key {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for Key {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl From<&str> for Key {
    fn from(name: &str) -> Key {
        Key::new(name)
    }
}

impl From<&String> for Key {
    fn from(name: &String) -> Key {
        Key::new(name)
    }
}

impl From<String> for Key {
    fn from(name: String) -> Key {
        Key::new(&name)
    }
}

impl From<&Key> for Key {
    fn from(key: &Key) -> Key {
        key.clone()
    }
}

impl From<Key> for String {
    fn from(key: Key) -> String {
        Arc::unwrap_or_clone(key.0)
    }
}

impl PartialEq<str> for Key {
    fn eq(&self, other: &str) -> bool {
        &*self.0 == other
    }
}

impl PartialEq<&str> for Key {
    fn eq(&self, other: &&str) -> bool {
        &*self.0 == *other
    }
}

impl PartialEq<String> for Key {
    fn eq(&self, other: &String) -> bool {
        *self.0 == **other
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&*self.0, f)
    }
}

impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Serialize for Key {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Key, D::Error> {
        struct Visitor;
        impl serde::de::Visitor<'_> for Visitor {
            type Value = Key;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a name")
            }
            fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Key, E> {
                Ok(Key::new(v))
            }
        }
        d.deserialize_str(Visitor)
    }
}

/// Element attributes, element styles and rule declarations: interned names to values, in the
/// order they were written. CSS declarations are order-sensitive — a later shorthand
/// (`margin:0`) overrides an earlier longhand (`margin-left:10px`) — so this keeps insertion
/// order instead of sorting names. It still serializes as one JSON object, keys in that order.
#[derive(Clone)]
pub struct Props<V = String> {
    entries: Vec<(Key, V)>,
}

/// A transaction patch for declaration or attribute maps: `None` removes a name, `Some` sets
/// it. Entries stay in the order the patch lists them.
pub type PropsPatch = Props<Option<String>>;

impl<V> Default for Props<V> {
    fn default() -> Self {
        Props { entries: Vec::new() }
    }
}

impl<V> Props<V> {
    pub fn new() -> Self {
        Props::default()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    fn position<Q: AsRef<str> + ?Sized>(&self, key: &Q) -> Option<usize> {
        let key = key.as_ref();
        self.entries.iter().position(|(name, _)| name.as_str() == key)
    }

    pub fn get<Q: AsRef<str> + ?Sized>(&self, key: &Q) -> Option<&V> {
        self.position(key).map(|i| &self.entries[i].1)
    }

    pub fn get_mut<Q: AsRef<str> + ?Sized>(&mut self, key: &Q) -> Option<&mut V> {
        let i = self.position(key)?;
        Some(&mut self.entries[i].1)
    }

    pub fn contains_key<Q: AsRef<str> + ?Sized>(&self, key: &Q) -> bool {
        self.position(key).is_some()
    }

    /// Replaces `key`'s value where it already sits, or appends it, so first-seen order holds.
    pub fn insert(&mut self, key: Key, value: V) -> Option<V> {
        if let Some(i) = self.position(key.as_str()) {
            return Some(std::mem::replace(&mut self.entries[i].1, value));
        }
        self.entries.push((key, value));
        None
    }

    pub fn remove<Q: AsRef<str> + ?Sized>(&mut self, key: &Q) -> Option<V> {
        let i = self.position(key)?;
        Some(self.entries.remove(i).1)
    }

    pub fn iter(&self) -> impl Iterator<Item = (&Key, &V)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&Key, &mut V)> {
        self.entries.iter_mut().map(|(k, v)| (&*k, v))
    }

    pub fn keys(&self) -> impl Iterator<Item = &Key> {
        self.entries.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &V> {
        self.entries.iter().map(|(_, v)| v)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut V> {
        self.entries.iter_mut().map(|(_, v)| v)
    }

    pub fn retain<F: FnMut(&Key, &mut V) -> bool>(&mut self, mut f: F) {
        self.entries.retain_mut(|(k, v)| f(k, v));
    }

    /// Reorders the entries in place, keeping each key's value.
    pub fn sort_by<F: FnMut(&Key, &Key) -> std::cmp::Ordering>(&mut self, mut compare: F) {
        self.entries.sort_by(|a, b| compare(&a.0, &b.0));
    }

    pub fn entry(&mut self, key: Key) -> Entry<'_, V> {
        match self.position(key.as_str()) {
            Some(i) => Entry::Occupied(&mut self.entries[i].1),
            None => Entry::Vacant(self, key),
        }
    }
}

/// One property looked up for insertion; the vacant arm appends at the end.
pub enum Entry<'a, V> {
    Occupied(&'a mut V),
    Vacant(&'a mut Props<V>, Key),
}

impl<'a, V> Entry<'a, V> {
    pub fn or_insert(self, value: V) -> &'a mut V {
        self.or_insert_with(|| value)
    }

    pub fn or_default(self) -> &'a mut V
    where
        V: Default,
    {
        self.or_insert_with(V::default)
    }

    pub fn or_insert_with<F: FnOnce() -> V>(self, make: F) -> &'a mut V {
        match self {
            Entry::Occupied(value) => value,
            Entry::Vacant(props, key) => {
                props.entries.push((key, make()));
                &mut props.entries.last_mut().expect("just pushed").1
            }
        }
    }
}

impl<V: PartialEq> PartialEq for Props<V> {
    /// Same names, values and order: reordered declarations can compute differently.
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len()
            && self.iter().zip(other.iter()).all(|((ak, av), (bk, bv))| ak == bk && av == bv)
    }
}

impl<V: Eq> Eq for Props<V> {}

impl<V: Hash> Hash for Props<V> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.entries.hash(state);
    }
}

impl<V: Ord> PartialOrd for Props<V> {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl<V: Ord> Ord for Props<V> {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.entries.cmp(&other.entries)
    }
}

impl<V: fmt::Debug> fmt::Debug for Props<V> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

impl<Q: AsRef<str> + ?Sized, V> std::ops::Index<&Q> for Props<V> {
    type Output = V;
    fn index(&self, key: &Q) -> &V {
        self.get(key).expect("no entry found for key")
    }
}

pub struct IntoIter<V> {
    entries: std::vec::IntoIter<(Key, V)>,
}

impl<V> Iterator for IntoIter<V> {
    type Item = (Key, V);
    fn next(&mut self) -> Option<(Key, V)> {
        self.entries.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.entries.size_hint()
    }
}

impl<V> IntoIterator for Props<V> {
    type Item = (Key, V);
    type IntoIter = IntoIter<V>;
    fn into_iter(self) -> IntoIter<V> {
        IntoIter { entries: self.entries.into_iter() }
    }
}

impl<'a, V> IntoIterator for &'a Props<V> {
    type Item = (&'a Key, &'a V);
    type IntoIter = std::iter::Map<std::slice::Iter<'a, (Key, V)>, fn(&'a (Key, V)) -> (&'a Key, &'a V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter().map(|(k, v)| (k, v))
    }
}

impl<'a, V> IntoIterator for &'a mut Props<V> {
    type Item = (&'a Key, &'a mut V);
    type IntoIter = std::iter::Map<std::slice::IterMut<'a, (Key, V)>, fn(&'a mut (Key, V)) -> (&'a Key, &'a mut V)>;
    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter_mut().map(|(k, v)| (&*k, v))
    }
}

impl<V> Extend<(Key, V)> for Props<V> {
    fn extend<T: IntoIterator<Item = (Key, V)>>(&mut self, iter: T) {
        for (key, value) in iter {
            self.insert(key, value);
        }
    }
}

impl<V> FromIterator<(Key, V)> for Props<V> {
    fn from_iter<T: IntoIterator<Item = (Key, V)>>(iter: T) -> Self {
        let iter = iter.into_iter();
        let mut out = Props { entries: Vec::with_capacity(iter.size_hint().0.min(64)) };
        out.extend(iter);
        out
    }
}

impl<const N: usize> From<[(Key, String); N]> for Props<String> {
    fn from(items: [(Key, String); N]) -> Self {
        items.into_iter().collect()
    }
}

impl<const N: usize> From<[(String, Option<String>); N]> for Props<Option<String>> {
    fn from(items: [(String, Option<String>); N]) -> Self {
        items.into_iter().map(|(k, v)| (Key::new(&k), v)).collect()
    }
}

impl From<std::collections::BTreeMap<String, Option<String>>> for Props<Option<String>> {
    fn from(map: std::collections::BTreeMap<String, Option<String>>) -> Self {
        map.into_iter().map(|(k, v)| (Key::new(&k), v)).collect()
    }
}

impl<V: Serialize> Serialize for Props<V> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.entries.len()))?;
        for (key, value) in &self.entries {
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

impl<'de, V: Deserialize<'de>> Deserialize<'de> for Props<V> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct PropsVisitor<V>(std::marker::PhantomData<V>);
        impl<'de, V: Deserialize<'de>> serde::de::Visitor<'de> for PropsVisitor<V> {
            type Value = Props<V>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("a map of names to values")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<Props<V>, A::Error> {
                // Tagged nodes usually know the exact count. A single
                // attribute shouldn't reserve room for four on every node.
                let mut out = Props { entries: Vec::with_capacity(map.size_hint().unwrap_or(0).min(64)) };
                while let Some((key, value)) = map.next_entry::<Key, V>()? {
                    out.insert(key, value);
                }
                Ok(out)
            }
        }
        deserializer.deserialize_map(PropsVisitor(std::marker::PhantomData))
    }
}

/// Property maps read and written by name: [`Props`] and the plain `BTreeMap` patches that
/// transactions carry between documents.
pub trait PropertyMap<V> {
    fn names(&self) -> Vec<String>;
    fn get_prop(&self, name: &str) -> Option<&V>;
    fn get_prop_mut(&mut self, name: &str) -> Option<&mut V>;
    fn insert_prop(&mut self, name: String, value: V) -> Option<V>;
    fn remove_prop(&mut self, name: &str) -> Option<V>;
}

impl<V> PropertyMap<V> for Props<V> {
    fn names(&self) -> Vec<String> {
        self.entries.iter().map(|(k, _)| k.as_str().to_owned()).collect()
    }
    fn get_prop(&self, name: &str) -> Option<&V> {
        self.get(name)
    }
    fn get_prop_mut(&mut self, name: &str) -> Option<&mut V> {
        self.get_mut(name)
    }
    fn insert_prop(&mut self, name: String, value: V) -> Option<V> {
        self.insert(Key::new(&name), value)
    }
    fn remove_prop(&mut self, name: &str) -> Option<V> {
        self.remove(name)
    }
}

impl<K: Borrow<str> + Ord + From<String>, V> PropertyMap<V> for std::collections::BTreeMap<K, V> {
    fn names(&self) -> Vec<String> {
        self.keys().map(|k| k.borrow().to_owned()).collect()
    }
    fn get_prop(&self, name: &str) -> Option<&V> {
        self.get(name)
    }
    fn get_prop_mut(&mut self, name: &str) -> Option<&mut V> {
        self.get_mut(name)
    }
    fn insert_prop(&mut self, name: String, value: V) -> Option<V> {
        self.insert(name.into(), value)
    }
    fn remove_prop(&mut self, name: &str) -> Option<V> {
        self.remove(name)
    }
}


/// Whether `name` is a CSS shorthand that expands to longhands.
pub fn is_shorthand(name: &str) -> bool {
    matches!(
        name,
        "container"
            | "margin"
            | "padding"
            | "inset"
            | "border-width"
            | "border-style"
            | "border-color"
            | "border"
            | "border-top"
            | "border-right"
            | "border-bottom"
            | "border-left"
            | "border-radius"
            | "gap"
            | "grid-gap"
            | "grid-row-gap"
            | "grid-column-gap"
            | "place-items"
            | "place-content"
            | "place-self"
            | "flex-flow"
            | "flex"
            | "overflow"
            | "grid-column"
            | "grid-row"
            | "background"
            | "mask"
            | "font"
            | "text-decoration"
            | "-webkit-text-stroke"
            | "outline"
            | "margin-inline"
            | "margin-block"
            | "padding-inline"
            | "padding-block"
            | "inset-inline"
            | "inset-block"
            | "border-inline"
            | "border-block"
            | "border-inline-start"
            | "border-inline-end"
            | "border-block-start"
            | "border-block-end"
            | "border-inline-width"
            | "border-inline-style"
            | "border-inline-color"
            | "border-block-width"
            | "border-block-style"
            | "border-block-color"
    )
}

/// The property `name` is another name for: the prefixed ones a shorthand sets go by the standard
/// one, so the shorthand and the longhand reset each other.
pub fn standard_name(name: &str) -> &str {
    let standard = name.strip_prefix("-webkit-");
    standard.filter(|n| matches!(*n, "background-clip" | "mask" | "mask-image" | "mask-position" | "mask-size" | "mask-repeat")).unwrap_or(name)
}
