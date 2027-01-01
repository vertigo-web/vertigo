use std::{
    cell::{Cell, RefCell},
    hash::Hash,
    rc::Rc,
};

use crate::{
    Computed, ToComputed, fast_hash::FastMap, reactive::WeakComputed, struct_mut::ValueMut,
};

/// One entry in a [`keyed_computed_list`]: a stable key plus a per-item value.
///
/// For [`keyed_computed_list`] itself, `V` is [`Computed<T>`]. `PartialEq` then
/// compares the key and the identity of that `Computed` (not the item value), so
/// observers of the outer list ignore in-place item updates.
pub struct KeyedListItem<K, V> {
    pub key: K,
    pub value: V,
}

impl<K: Clone, V: Clone> Clone for KeyedListItem<K, V> {
    fn clone(&self) -> Self {
        KeyedListItem {
            key: self.key.clone(),
            value: self.value.clone(),
        }
    }
}

impl<K: PartialEq, V: PartialEq> PartialEq for KeyedListItem<K, V> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key && self.value == other.value
    }
}

/// One row of the list, shared by the list and the row's `Computed`.
struct Row<T> {
    value: ValueMut<T>,
    /// The key isn't in the list any more, though someone still has the row's `Computed`.
    departed: Cell<bool>,
}

/// What the list knows about one key.
struct Entry<T: Clone + PartialEq + 'static> {
    /// The pass that last saw the key.
    seen: u64,
    row: Rc<Row<T>>,
    /// Weak, as a row reads the list. The rows are held by what the list returns.
    computed: Option<WeakComputed<T>>,
}

/// The rows by their keys: those in the list, and those that left it while someone still has
/// their `Computed`.
type Rows<K, T> = Rc<RefCell<FastMap<K, Entry<T>>>>;

/// Maps a reactive list into a reactive list of per-item [`Computed`]s, reusing the same
/// `Computed` instance for each key across updates (Solid `<For>`-style).
///
/// The **outer** computed changes when membership or order changes. Each **inner**
/// `Computed` changes only when that item's value changes (`T: PartialEq`). Duplicate
/// keys are logged and skipped (the first occurrence is kept).
///
/// If a per-item `Computed` is read after its key has left the source list, the last
/// seen value is returned, and once the key is back, the row follows it again. A row someone
/// still has when the list moves on without it is reported, because that means an observer
/// outlived the row. Drop observers when a row unmounts.
///
/// This is the `Computed`-to-`Computed` transform used by
/// [`render_list`](crate::render::render_list) /
/// [`render_list_memo`](crate::render::render_list_memo).
///
/// ```rust
/// use vertigo::{keyed_computed_list, transaction, Value};
///
/// #[derive(Clone, PartialEq, Debug)]
/// struct Person {
///     id: u32,
///     name: String,
/// }
///
/// let people = Value::new(vec![Person {
///     id: 1,
///     name: "Ann".into(),
/// }]);
///
/// let rows = keyed_computed_list(people.to_computed(), |person| person.id);
///
/// transaction(|ctx| {
///     let list = rows.get(ctx);
///     assert_eq!(list.len(), 1);
///     assert_eq!(list[0].key, 1);
///     assert_eq!(list[0].value.get(ctx).name, "Ann");
/// });
/// ```
///
/// # Cost of an update
///
/// One update of an n-row list is O(n) whatever changed, and that is inherent here: the
/// source is a `Computed<Vec<T>>`, so reading it copies the vector, and each item has to be
/// compared with the last one. It is only that, though, one hash lookup and one comparison per
/// item: a row whose item is the same as before is left alone, by the graph too.
pub fn keyed_computed_list<T, K>(
    items: impl ToComputed<Vec<T>>,
    get_key: impl Fn(&T) -> K + 'static,
) -> Computed<Vec<KeyedListItem<K, Computed<T>>>>
where
    T: Clone + PartialEq + 'static,
    K: Clone + Eq + Hash + 'static,
{
    let items = items.to_computed();
    let rows: Rows<K, T> = Rc::new(RefCell::new(FastMap::default()));

    // The order of the keys, and on the way to it the value of each row.
    //
    // A row is made stale here, by name, when its own item changed. If rows were computed from
    // something they all read, like a map of the items, any key joining or leaving the list would
    // change it and refresh every one of them, to find that nothing changed.
    let order = Computed::from({
        let rows = rows.clone();
        let pass = Cell::new(0);

        move |ctx| {
            let items = items.get(ctx);

            pass.set(pass.get() + 1);
            let (order, stale) = update_rows(&rows, items, &get_key, pass.get());

            for row in stale {
                row.mark_stale();
            }

            Rc::new(order)
        }
    });

    // Each row reads this before its value, so that a row read in the middle of a wave has the list
    // brought up to date first. It never changes, so it never refreshes the rows itself.
    let up_to_date = Computed::from({
        let order = order.clone();
        move |ctx| {
            order.get(ctx);
        }
    });

    Computed::from(move |ctx| {
        let order = order.get(ctx);
        let mut result_list = Vec::with_capacity(order.len());
        let mut entries = rows.borrow_mut();

        for key in order.iter() {
            // The pass that made `order` has put every key of it in. Skipping rather than
            // panicking is what a future edit that breaks that should cost.
            let Some(entry) = entries.get_mut(key) else {
                continue;
            };

            let value = match entry.computed.as_ref().and_then(WeakComputed::upgrade) {
                Some(computed) => computed,
                None => {
                    let computed = row_computed(RowHandle {
                        key: key.clone(),
                        row: entry.row.clone(),
                        rows: rows.clone(),
                        up_to_date: up_to_date.clone(),
                    });
                    entry.computed = Some(computed.downgrade());
                    computed
                }
            };

            result_list.push(KeyedListItem {
                key: key.clone(),
                value,
            });
        }

        result_list
    })
}

/// One pass over the items: brings `rows` up to date with them, and returns the keys in order,
/// and the `Computed`s of the rows whose item changed.
fn update_rows<T, K>(
    rows: &Rows<K, T>,
    items: Vec<T>,
    get_key: &impl Fn(&T) -> K,
    pass: u64,
) -> (Vec<K>, Vec<Computed<T>>)
where
    T: Clone + PartialEq + 'static,
    K: Clone + Eq + Hash,
{
    let mut order = Vec::with_capacity(items.len());
    let mut stale = Vec::new();
    let mut rows = rows.borrow_mut();

    for item in items {
        let key = get_key(&item);

        match rows.get_mut(&key) {
            Some(entry) if entry.seen == pass => {
                log::error!("keyed_computed_list: duplicate key; keeping the first occurrence");
                continue;
            }
            Some(entry) => {
                entry.seen = pass;
                entry.row.departed.set(false);

                if !entry.row.value.map(|value| *value == item) {
                    entry.row.value.set(item);
                    stale.extend(entry.computed.as_ref().and_then(WeakComputed::upgrade));
                }
            }
            None => {
                let row = Rc::new(Row {
                    value: ValueMut::new(item),
                    departed: Cell::new(false),
                });
                rows.insert(
                    key.clone(),
                    Entry {
                        seen: pass,
                        row,
                        computed: None,
                    },
                );
            }
        }

        order.push(key);
    }

    // More rows than keys: some have left, now or before.
    if rows.len() > order.len() {
        rows.retain(|_, entry| entry.seen == pass || is_kept_without_key(entry));
    }

    (order, stale)
}

/// Whether someone still has the `Computed` of a row whose key isn't in the list.
///
/// In the pass that finds the key gone, that's ordinary: whoever renders the list lets go of the
/// row only when the list has changed, which comes after. In a later one it means something kept
/// the row and goes on using it after the list let go of it, which is worth saying.
fn is_kept_without_key<T: Clone + PartialEq + 'static>(entry: &Entry<T>) -> bool {
    let Some(computed) = entry.computed.as_ref().and_then(WeakComputed::upgrade) else {
        return false;
    };

    if entry.row.departed.replace(true) && computed.has_value() {
        log::error!(
            "keyed_computed_list: item Computed was read after its key left the source list; returning last value"
        );
    }

    true
}

/// What the `Computed` of a row holds on to.
struct RowHandle<K: Eq + Hash, T: Clone + PartialEq + 'static> {
    key: K,
    row: Rc<Row<T>>,
    rows: Rows<K, T>,
    up_to_date: Computed<()>,
}

impl<K: Eq + Hash, T: Clone + PartialEq + 'static> Drop for RowHandle<K, T> {
    /// The list forgets a row that has left it once nobody has it, not only when it next changes:
    /// emptying a long list frees all of it.
    fn drop(&mut self) {
        if !self.row.departed.get() {
            return;
        }

        // Borrowed when an item that is just being replaced has held the row. The next pass
        // drops the entry then.
        if let Ok(mut rows) = self.rows.try_borrow_mut() {
            rows.remove(&self.key);
        }
    }
}

/// The `Computed` for one row. It's computed again only when the list makes it stale.
fn row_computed<K, T>(handle: RowHandle<K, T>) -> Computed<T>
where
    T: Clone + PartialEq + 'static,
    K: Eq + Hash + 'static,
{
    Computed::from(move |ctx| {
        handle.up_to_date.get(ctx);
        handle.row.value.get()
    })
}
