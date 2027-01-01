use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

use crate::{
    Computed, DropResource, KeyedListItem, Value, keyed_computed_list, struct_mut::ValueMut,
    transaction,
};

#[derive(Clone, PartialEq, Debug)]
struct Person {
    id: &'static str,
    name: &'static str,
    age: i32,
}

fn bob() -> Person {
    Person {
        id: "1",
        name: "Bob",
        age: 43,
    }
}

fn frank(age: i32) -> Person {
    Person {
        id: "2",
        name: "Frank",
        age,
    }
}

/// Like a JS `Signal.set(newArray)`: every assignment notifies, even when the
/// payload is structurally equal. `Value<Vec<_>>` would swallow that case via `PartialEq`.
#[derive(Clone)]
struct SignalList(Vec<Person>);

impl PartialEq for SignalList {
    fn eq(&self, _other: &Self) -> bool {
        false
    }
}

#[derive(Clone, Debug, PartialEq)]
struct CleanDumpItem {
    id: &'static str,
    name: &'static str,
    age: i32,
    revision: u32,
}

#[derive(Clone, Debug, PartialEq)]
struct CleanDump {
    list_revision: u32,
    items: Vec<CleanDumpItem>,
}

struct DumpItem {
    id: &'static str,
    name: RefCell<&'static str>,
    age: RefCell<i32>,
    revision: RefCell<u32>,
    _unsubscribe: RefCell<Option<DropResource>>,
}

struct Dump {
    list_revision: u32,
    items: Vec<Rc<DumpItem>>,
}

/// Mirrors the TypeScript `autorun` dump: subscribe to the outer list, and for each
/// new key start a nested subscribe on that row's `Computed`.
fn watch_dump(
    list: Computed<Vec<KeyedListItem<&'static str, Computed<Person>>>>,
) -> (Rc<RefCell<Dump>>, DropResource) {
    let dump = Rc::new(RefCell::new(Dump {
        list_revision: 0,
        items: Vec::new(),
    }));

    let unsub = list.subscribe({
        let dump = dump.clone();
        move |rows| {
            let mut dump = dump.borrow_mut();

            let mut prev: HashMap<&'static str, Rc<DumpItem>> = HashMap::new();
            for item in dump.items.drain(..) {
                prev.insert(item.id, item);
            }

            let mut new_items = Vec::new();
            for record in rows {
                let id = record.key;
                if let Some(prev_item) = prev.remove(&id) {
                    new_items.push(prev_item);
                    continue;
                }

                let new_item = Rc::new(DumpItem {
                    id,
                    name: RefCell::new(""),
                    age: RefCell::new(0),
                    revision: RefCell::new(0),
                    _unsubscribe: RefCell::new(None),
                });

                let item_unsub = record.value.subscribe({
                    let new_item = new_item.clone();
                    move |person| {
                        *new_item.name.borrow_mut() = person.name;
                        *new_item.age.borrow_mut() = person.age;
                        *new_item.revision.borrow_mut() += 1;
                    }
                });
                *new_item._unsubscribe.borrow_mut() = Some(item_unsub);
                new_items.push(new_item);
            }

            dump.items = new_items;
            dump.list_revision += 1;
        }
    });

    (dump, unsub)
}

fn get_dump(dump: &RefCell<Dump>) -> CleanDump {
    let dump = dump.borrow();
    CleanDump {
        list_revision: dump.list_revision,
        items: dump
            .items
            .iter()
            .map(|item| CleanDumpItem {
                id: item.id,
                name: *item.name.borrow(),
                age: *item.age.borrow(),
                revision: *item.revision.borrow(),
            })
            .collect(),
    }
}

fn people_computed(source: &Value<SignalList>) -> Computed<Vec<Person>> {
    let source = source.clone();
    Computed::from(move |ctx| source.get(ctx).0)
}

#[test]
fn exposes_computed_values_for_the_initial_list() {
    let source = Value::new(SignalList(Vec::new()));
    let list = keyed_computed_list(people_computed(&source), |item| item.id);

    let (dump, _watch) = watch_dump(list);

    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 1,
            items: vec![],
        }
    );

    source.set(SignalList(vec![bob()]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 2,
            items: vec![CleanDumpItem {
                id: "1",
                name: "Bob",
                age: 43,
                revision: 1,
            }],
        }
    );

    // New array, same content — source notifies, keyed list must not.
    source.set(SignalList(vec![bob()]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 2,
            items: vec![CleanDumpItem {
                id: "1",
                name: "Bob",
                age: 43,
                revision: 1,
            }],
        }
    );

    source.set(SignalList(vec![bob(), frank(23)]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 3,
            items: vec![
                CleanDumpItem {
                    id: "1",
                    name: "Bob",
                    age: 43,
                    revision: 1,
                },
                CleanDumpItem {
                    id: "2",
                    name: "Frank",
                    age: 23,
                    revision: 1,
                },
            ],
        }
    );

    source.set(SignalList(vec![bob(), frank(24)]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 3,
            items: vec![
                CleanDumpItem {
                    id: "1",
                    name: "Bob",
                    age: 43,
                    revision: 1,
                },
                CleanDumpItem {
                    id: "2",
                    name: "Frank",
                    age: 24,
                    revision: 2,
                },
            ],
        }
    );

    source.set(SignalList(vec![frank(24)]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 4,
            items: vec![CleanDumpItem {
                id: "2",
                name: "Frank",
                age: 24,
                revision: 2,
            }],
        }
    );

    source.set(SignalList(vec![frank(30)]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 4,
            items: vec![CleanDumpItem {
                id: "2",
                name: "Frank",
                age: 30,
                revision: 3,
            }],
        }
    );

    source.set(SignalList(vec![frank(30)]));
    assert_eq!(
        get_dump(&dump),
        CleanDump {
            list_revision: 4,
            items: vec![CleanDumpItem {
                id: "2",
                name: "Frank",
                age: 30,
                revision: 3,
            }],
        }
    );
}

/// A row notifies only when its own value changes. Rewriting the list with equal
/// content, reordering it, or adding a key must leave the existing rows quiet.
#[test]
fn unchanged_rows_do_not_notify() {
    fn zoe() -> Person {
        Person {
            id: "3",
            name: "Zoe",
            age: 30,
        }
    }

    let source = Value::new(SignalList(vec![bob(), frank(23)]));
    let list = keyed_computed_list(people_computed(&source), |item| item.id);

    let (bob_row, frank_row) = transaction(|ctx| {
        let rows = list.get(ctx);
        (rows[0].value.clone(), rows[1].value.clone())
    });

    let bob_calls = Rc::new(Cell::new(0));
    let frank_calls = Rc::new(Cell::new(0));

    let _bob_sub = bob_row.subscribe({
        let bob_calls = bob_calls.clone();
        move |_| bob_calls.set(bob_calls.get() + 1)
    });
    let _frank_sub = frank_row.subscribe({
        let frank_calls = frank_calls.clone();
        move |_| frank_calls.set(frank_calls.get() + 1)
    });

    // `subscribe` delivers the current value straight away.
    assert_eq!((bob_calls.get(), frank_calls.get()), (1, 1), "initial read");

    // A brand new list carrying structurally equal rows.
    source.set(SignalList(vec![bob(), frank(23)]));
    assert_eq!(
        (bob_calls.get(), frank_calls.get()),
        (1, 1),
        "equal content"
    );

    // Same membership, different order.
    source.set(SignalList(vec![frank(23), bob()]));
    assert_eq!((bob_calls.get(), frank_calls.get()), (1, 1), "reorder");

    // A key appears; the rows that were already there are untouched.
    source.set(SignalList(vec![frank(23), bob(), zoe()]));
    assert_eq!((bob_calls.get(), frank_calls.get()), (1, 1), "new key");

    // Only the row that really changed notifies.
    source.set(SignalList(vec![frank(24), bob(), zoe()]));
    assert_eq!(
        (bob_calls.get(), frank_calls.get()),
        (1, 2),
        "only Frank changed"
    );
}

/// Building a keyed list allocates graph nodes. Doing that from a computed that re-runs
/// while the graph is being refreshed must work - a render closure reached during an update
/// is exactly that situation.
#[test]
fn can_be_built_during_a_refresh() {
    let trigger = Value::new(1);

    let ages = Computed::from({
        let trigger = trigger.clone();
        move |ctx| {
            let age = trigger.get(ctx);
            let source = Value::new(vec![Person {
                id: "1",
                name: "Ann",
                age,
            }]);

            let list = keyed_computed_list(source.to_computed(), |item| item.id);

            list.get(ctx)
                .iter()
                .map(|row| row.value.get(ctx).age)
                .collect::<Vec<_>>()
        }
    });

    let seen = Rc::new(RefCell::new(Vec::new()));
    let _subscription = ages.subscribe({
        let seen = seen.clone();
        move |ages| seen.borrow_mut().push(ages)
    });

    assert_eq!(*seen.borrow(), vec![vec![1]]);

    // Re-runs the closure - and so builds a second keyed list - mid-refresh.
    trigger.set(2);

    assert_eq!(*seen.borrow(), vec![vec![1], vec![2]]);
}

/// The duplicate-key path logs and skips; make sure it does so safely mid-refresh too.
#[test]
fn duplicate_keys_during_a_refresh() {
    let trigger = Value::new(1);

    let names = Computed::from({
        let trigger = trigger.clone();
        move |ctx| {
            let age = trigger.get(ctx);
            let source = Value::new(vec![
                Person {
                    id: "1",
                    name: "first",
                    age,
                },
                Person {
                    id: "1",
                    name: "duplicate",
                    age,
                },
            ]);

            let list = keyed_computed_list(source.to_computed(), |item| item.id);

            list.get(ctx)
                .iter()
                .map(|row| row.value.get(ctx).name)
                .collect::<Vec<_>>()
        }
    });

    let seen = Rc::new(RefCell::new(Vec::new()));
    let _subscription = names.subscribe({
        let seen = seen.clone();
        move |names| seen.borrow_mut().push(names)
    });

    trigger.set(2);

    assert_eq!(*seen.borrow(), vec![vec!["first"]]);
}

/// Counts how often the item type is cloned, to pin down the cost of an update.
#[derive(Debug)]
struct Counted {
    id: u32,
    value: u32,
    clones: Rc<Cell<usize>>,
}

impl Clone for Counted {
    fn clone(&self) -> Self {
        self.clones.set(self.clones.get() + 1);

        Counted {
            id: self.id,
            value: self.value,
            clones: self.clones.clone(),
        }
    }
}

impl PartialEq for Counted {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.value == other.value
    }
}

/// Build a list of `rows` rows and report how many item clones it costs to change one row, and to
/// add one. `observe_rows` - whether each row is observed the way a rendered list does, or the
/// list alone.
fn clones_for_updates(rows: u32, observe_rows: bool) -> (usize, usize) {
    let clones = Rc::new(Cell::new(0));

    let build = |rows: u32, first_value: u32| {
        (0..rows)
            .map(|id| Counted {
                id,
                value: if id == 0 { first_value } else { id },
                clones: clones.clone(),
            })
            .collect::<Vec<_>>()
    };

    let source = Value::new(build(rows, 0));
    let list = keyed_computed_list(source.to_computed(), |item| item.id);

    let row_subscriptions = transaction(|ctx| list.get(ctx))
        .into_iter()
        .filter(|_| observe_rows)
        .map(|item| item.value.subscribe(|_| {}))
        .collect::<Vec<_>>();
    let _list_subscription = list.subscribe(|_| {});

    clones.set(0);
    source.set(build(rows, 1));
    let changed = clones.replace(0);
    source.set(build(rows + 1, 1));
    let added = clones.get();

    drop(row_subscriptions);
    (changed, added)
}

/// Changing one row must cost work proportional to the list, not to its square.
///
/// `Computed::get` hands back a clone of the cached value, so if a row read anything that owns
/// the items, each of the n rows would copy all n of them on every update.
#[test]
fn one_row_update_scales_linearly() {
    let (small, _) = clones_for_updates(20, true);
    let (large, _) = clones_for_updates(80, true);

    assert!(
        large < small * 6,
        "updating one row looks quadratic: 20 rows cost {small} clones, \
         80 rows cost {large} (linear would be about 4x, quadratic about 16x)"
    );
}

/// A row whose item is the same as before isn't even refreshed.
///
/// `unchanged_rows_do_not_notify` can't tell: a row refreshed for nothing is quiet too, thanks to
/// the equality cutoff, but it has looked its item up and copied it. That was three quarters of
/// the cost of adding one row to five hundred. So what observing the rows adds to an update has to
/// be the same however long the list is.
#[test]
fn unchanged_rows_are_not_refreshed() {
    let added_by_rows = |rows: u32| {
        let (changed, added) = clones_for_updates(rows, true);
        let (changed_alone, added_alone) = clones_for_updates(rows, false);
        (changed - changed_alone, added - added_alone)
    };

    let (changed, added) = added_by_rows(10);

    assert!(changed > 0, "the row that changed is refreshed");
    assert_eq!(added, 0, "no row changes when another one is added");
    assert_eq!((changed, added), added_by_rows(100));
}

/// A row that outlives its key keeps its own last value, and nothing else.
///
/// The counts below are for the *same* stale row in a ten-row and a hundred-row list: if they
/// differ, the row is holding the list.
#[test]
fn a_stale_row_does_not_pin_the_rest_of_the_list() {
    #[derive(Clone, Debug)]
    struct Tracked {
        id: u32,
        /// Never read - counted. `Rc::strong_count` on the handle below is how many copies
        /// of this item are still alive somewhere in the graph.
        #[expect(dead_code, reason = "counted through Rc::strong_count, not read")]
        alive: Rc<()>,
    }

    impl PartialEq for Tracked {
        fn eq(&self, other: &Self) -> bool {
            self.id == other.id
        }
    }

    let retained_after_clearing = |rows: u32| {
        let alive = Rc::new(());

        let source = Value::new(
            (0..rows)
                .map(|id| Tracked {
                    id,
                    alive: alive.clone(),
                })
                .collect::<Vec<_>>(),
        );
        let list = keyed_computed_list(source.to_computed(), |item| item.id);
        let stale = transaction(|ctx| list.get(ctx)[3].value.clone());

        source.set(Vec::new());

        transaction(|ctx| {
            assert_eq!(stale.get(ctx).id, 3);
        });

        Rc::strong_count(&alive)
    };

    let small = retained_after_clearing(10);
    let large = retained_after_clearing(100);

    assert_eq!(
        small, large,
        "a stale row retained {small} items out of 10 and {large} out of 100, \
         so it is holding on to the list rather than to its own value"
    );
}

/// Emptying a list frees its rows at once, their keys too, rather than when it next changes.
#[test]
fn a_row_nobody_has_is_forgotten() {
    #[derive(Clone, PartialEq, Eq, Hash)]
    struct Key(u32, Rc<()>);

    let alive = Rc::new(());
    let source = Value::new(
        (0..10)
            .map(|id| Key(id, alive.clone()))
            .collect::<Vec<Key>>(),
    );
    let list = keyed_computed_list(source.to_computed(), |item| item.clone());

    // Each row is observed for as long as it's in the list, as rendered rows are.
    let _observed = list.subscribe({
        let rows = ValueMut::new(Vec::new());
        move |list| {
            rows.set(
                list.into_iter()
                    .map(|row| row.value.subscribe(|_| {}))
                    .collect(),
            );
        }
    });
    assert!(Rc::strong_count(&alive) > 10);

    source.set(Vec::new());
    assert_eq!(Rc::strong_count(&alive), 1);
}

/// Rows read the list, and the list knows its rows: that must not keep either alive.
#[test]
fn a_list_nobody_has_is_freed() {
    let alive = Rc::new(());
    {
        let source = Value::new(vec![(1, alive.clone()), (2, alive.clone())]);
        let list = keyed_computed_list(source.to_computed(), |item| item.0);
        let rows = transaction(|ctx| {
            let rows = list.get(ctx);
            rows.iter().for_each(|row| drop(row.value.get(ctx)));
            rows
        });
        source.set(vec![(2, alive.clone()), (3, alive.clone())]);
        assert_eq!(rows.len(), 2);
    }
    assert_eq!(Rc::strong_count(&alive), 1);
}

/// A computed that another source has woken may read a row before the list has run in that wave.
/// The read has to bring the list up to date first, and the row with it.
#[test]
fn a_row_read_before_the_list_has_run_is_current() {
    for other_first in [true, false] {
        let other = Value::new(0);
        let source = Value::new(vec![bob(), frank(20)]);
        let list = keyed_computed_list(source.to_computed(), |item| item.id);
        let row = transaction(|ctx| list.get(ctx)[1].value.clone());

        let joined = Computed::from({
            let other = other.clone();
            move |ctx| (other.get(ctx), row.get(ctx).age)
        });

        let seen = Rc::new(RefCell::new(Vec::new()));
        let _sub = joined.subscribe({
            let seen = seen.clone();
            move |value| seen.borrow_mut().push(value)
        });
        let _list_sub = list.subscribe(|_| {});

        for step in 1..3 {
            transaction(|_| {
                if other_first {
                    other.set(step);
                }
                // The order changes too, so the list doesn't stop at its first node.
                source.set(match step {
                    1 => vec![frank(21), bob()],
                    _ => vec![bob(), frank(22)],
                });
                if !other_first {
                    other.set(step);
                }
            });
        }

        // Once per wave, and never one new value with one old.
        assert_eq!(
            *seen.borrow(),
            vec![(0, 20), (1, 21), (2, 22)],
            "other_first: {other_first}"
        );
    }
}

/// Someone who keeps a row across its key's absence sees what the key comes back with, and
/// everything after that.
#[test]
fn a_kept_row_follows_its_key_when_it_returns() {
    let source = Value::new(vec![frank(20), bob()]);
    let list = keyed_computed_list(source.to_computed(), |item| item.id);
    let _list_sub = list.clone().subscribe(|_| {});

    let row = transaction(|ctx| list.get(ctx)[0].value.clone());
    let ages = Rc::new(RefCell::new(Vec::new()));
    let _sub = row.subscribe({
        let ages = ages.clone();
        move |person| ages.borrow_mut().push(person.age)
    });

    source.set(vec![bob()]);
    source.set(vec![bob(), frank(21)]);
    source.set(vec![bob(), frank(22)]);

    assert_eq!(*ages.borrow(), vec![20, 21, 22]);
}

/// Counts what a keyed list actually does to its keys: how often it hashes one, and how
/// often it copies one.
#[derive(Debug, Default)]
struct KeyWork {
    hashes: Cell<usize>,
    clones: Cell<usize>,
}

/// A key that reports itself. Identity and hashing both come from `id` alone, so the
/// counters change nothing about how the list behaves.
#[derive(Debug)]
struct CountedKey {
    id: u32,
    work: Rc<KeyWork>,
}

impl Clone for CountedKey {
    fn clone(&self) -> Self {
        self.work.clones.set(self.work.clones.get() + 1);

        CountedKey {
            id: self.id,
            work: self.work.clone(),
        }
    }
}

impl std::hash::Hash for CountedKey {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.work.hashes.set(self.work.hashes.get() + 1);
        self.id.hash(state);
    }
}

impl PartialEq for CountedKey {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for CountedKey {}

#[derive(Clone, Debug)]
struct KeyedRow {
    key: CountedKey,
    value: u32,
}

impl PartialEq for KeyedRow {
    fn eq(&self, other: &Self) -> bool {
        self.key.id == other.key.id && self.value == other.value
    }
}

/// Build `rows` rows, observe them the way a rendered list does, change one row's value, and
/// report the key work that single update cost.
fn key_work_for_one_row_update(rows: u32) -> (usize, usize) {
    let work = Rc::new(KeyWork::default());

    let build = |first_value: u32| {
        (0..rows)
            .map(|id| KeyedRow {
                key: CountedKey {
                    id,
                    work: work.clone(),
                },
                value: if id == 0 { first_value } else { id },
            })
            .collect::<Vec<_>>()
    };

    let source = Value::new(build(0));
    let list = keyed_computed_list(source.to_computed(), |item| item.key.clone());

    let _row_subscriptions = transaction(|ctx| list.get(ctx))
        .into_iter()
        .map(|item| item.value.subscribe(|_| {}))
        .collect::<Vec<_>>();
    let _list_subscription = list.subscribe(|_| {});

    work.hashes.set(0);
    work.clones.set(0);
    source.set(build(1));

    (work.hashes.get(), work.clones.get())
}

/// A budget, not a shape.
///
/// [`one_row_update_scales_linearly`] pins the exponent; this pins the coefficient, which is
/// the thing an ordinary-looking edit here regresses. Every count below is per row of a list
/// that is only being *read* - one row's value changed, membership and order did not - so
/// each unit of it is paid by every row of every list on every update.
///
/// Measured at 100 rows: 100 hashes and 302 key clones, against 302 and 601 for the version whose
/// rows looked themselves up in a shared map. One more of either per row is over the budget. If
/// this fails, something started building an index again, or refreshing rows that didn't change.
#[test]
fn one_row_update_stays_within_its_key_budget() {
    const ROWS: usize = 100;
    const HASHES: usize = 2 * ROWS;
    const CLONES: usize = 4 * ROWS;

    let (hashes, clones) = key_work_for_one_row_update(ROWS as u32);

    assert!(
        hashes < HASHES,
        "one update of {ROWS} rows hashed a key {hashes} times, which has to be under {HASHES}"
    );
    assert!(
        clones < CLONES,
        "one update of {ROWS} rows cloned a key {clones} times, which has to be under {CLONES}"
    );
}

#[test]
fn keeps_the_first_item_when_duplicate_keys_appear() {
    let source = Value::new(vec![
        Person {
            id: "1",
            name: "first",
            age: 1,
        },
        Person {
            id: "1",
            name: "second",
            age: 2,
        },
        Person {
            id: "2",
            name: "other",
            age: 3,
        },
    ]);

    let list = keyed_computed_list(source.to_computed(), |item| item.id);

    transaction(|ctx| {
        let rows = list.get(ctx);
        let values: Vec<Person> = rows.iter().map(|item| item.value.get(ctx)).collect();
        let keys: Vec<&'static str> = rows.iter().map(|item| item.key).collect();

        assert_eq!(
            values,
            vec![
                Person {
                    id: "1",
                    name: "first",
                    age: 1,
                },
                Person {
                    id: "2",
                    name: "other",
                    age: 3,
                },
            ]
        );
        assert_eq!(keys, vec!["1", "2"]);
    });
}

/// Local copy of the TypeScript `mapKeyedListState` (not public API yet).
fn map_keyed_list_state<T, S, K>(
    list: Computed<Vec<KeyedListItem<K, Computed<T>>>>,
    create_state: impl Fn(Computed<T>) -> S + 'static,
) -> Computed<Vec<KeyedListItem<K, S>>>
where
    T: Clone + PartialEq + 'static,
    S: Clone + PartialEq + 'static,
    K: Clone + Eq + std::hash::Hash + 'static,
{
    let cache = Rc::new(ValueMut::new(HashMap::<K, KeyedListItem<K, S>>::new()));

    Computed::from(move |ctx| {
        let mut result = Vec::new();

        for item in list.get(ctx) {
            let next = cache.change(|cache| {
                if let Some(prev) = cache.get(&item.key) {
                    prev.clone()
                } else {
                    KeyedListItem {
                        key: item.key.clone(),
                        value: create_state(item.value.clone()),
                    }
                }
            });
            result.push(next);
        }

        cache.set(
            result
                .iter()
                .map(|item| (item.key.clone(), item.clone()))
                .collect(),
        );
        result
    })
}

#[test]
fn keyed_list_builds_a_keyed_computed_list() {
    let source = Value::new(vec![Person {
        id: "1",
        name: "Ann",
        age: 20,
    }]);

    let list = keyed_computed_list(source.to_computed(), |item| item.id);

    transaction(|ctx| {
        let rows: Vec<(&'static str, Person)> = list
            .get(ctx)
            .into_iter()
            .map(|item| (item.key, item.value.get(ctx)))
            .collect();

        assert_eq!(
            rows,
            vec![(
                "1",
                Person {
                    id: "1",
                    name: "Ann",
                    age: 20,
                }
            )]
        );
    });
}

#[derive(Clone)]
struct RowState {
    label: Computed<&'static str>,
}

impl PartialEq for RowState {
    fn eq(&self, other: &Self) -> bool {
        self.label == other.label
    }
}

#[test]
fn keyed_list_map_runs_create_state_once_per_key() {
    let source = Value::new(vec![Person {
        id: "1",
        name: "Ann",
        age: 20,
    }]);
    let create_count = Rc::new(std::cell::Cell::new(0));

    let list = keyed_computed_list(source.to_computed(), |item| item.id);
    let rows = map_keyed_list_state(list, {
        let create_count = create_count.clone();
        move |person| {
            create_count.set(create_count.get() + 1);
            RowState {
                label: Computed::from({
                    let person = person.clone();
                    move |ctx| person.get(ctx).name
                }),
            }
        }
    });

    let first_label_id = transaction(|ctx| {
        let rows = rows.get(ctx);
        assert_eq!(create_count.get(), 1);
        assert_eq!(rows[0].value.label.get(ctx), "Ann");
        rows[0].value.label.id()
    });

    source.set(vec![Person {
        id: "1",
        name: "Ann",
        age: 21,
    }]);

    transaction(|ctx| {
        let current = rows.get(ctx);
        assert_eq!(create_count.get(), 1);
        assert_eq!(current[0].value.label.id(), first_label_id);
        assert_eq!(current[0].value.label.get(ctx), "Ann");
    });

    source.set(vec![
        Person {
            id: "1",
            name: "Ann",
            age: 21,
        },
        Person {
            id: "2",
            name: "Bob",
            age: 30,
        },
    ]);

    transaction(|ctx| {
        let current = rows.get(ctx);
        assert_eq!(current.len(), 2);
        assert_eq!(create_count.get(), 2);
        assert_eq!(current[0].value.label.id(), first_label_id);
    });
}

#[test]
fn returns_last_value_after_key_leaves_the_list() {
    let source = Value::new(vec![bob()]);
    let list = keyed_computed_list(source.to_computed(), |item| item.id);

    let stale_item = transaction(|ctx| list.get(ctx)[0].value.clone());

    source.set(Vec::new());

    transaction(|ctx| {
        assert_eq!(list.get(ctx).len(), 0);
        assert_eq!(stale_item.get(ctx), bob());
    });
}

// --- the read-after-removal false positive -------------------------------------------------

/// Captures `log::error!` records for the current thread.
///
/// The logger is global and installed once, but the buffer it writes to is thread local, so
/// tests running in parallel do not see each other's records.
mod log_capture {
    use std::cell::RefCell;

    thread_local! {
        static RECORDS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) };
    }

    struct Capture;

    impl log::Log for Capture {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.level() <= log::Level::Error
        }

        fn log(&self, record: &log::Record<'_>) {
            if !self.enabled(record.metadata()) {
                return;
            }

            RECORDS.with(|slot| {
                if let Some(records) = slot.borrow_mut().as_mut() {
                    records.push(record.args().to_string());
                }
            });
        }

        fn flush(&self) {}
    }

    /// Run `body`, returning every error logged from this thread while it ran.
    pub fn errors_during(body: impl FnOnce()) -> Vec<String> {
        // Another test may have installed a logger first; either way one is now in place, and
        // `log` only lets the level be raised by whoever wins.
        let _ = log::set_logger(&Capture);
        log::set_max_level(log::LevelFilter::Error);

        RECORDS.with(|slot| *slot.borrow_mut() = Some(Vec::new()));
        body();
        RECORDS
            .with(|slot| slot.borrow_mut().take())
            .unwrap_or_default()
    }
}

/// Removing a row must not report a read after removal.
///
/// This is the demo's List tab in miniature, and the three things it needs are all load
/// bearing: the source is a `Computed<Vec<Computed<T>>>` keyed on `Computed::id()`, a second
/// subscriber is live on the same source, and a row is removed.
#[test]
fn removing_a_row_does_not_report_a_read_after_removal() {
    use crate::{self as vertigo, dom, render::render_list};

    fn item(text: &str) -> (Value<String>, Computed<String>) {
        let value = Value::new(text.to_string());
        let rendered = value.map(|text| format!("rendered: {text}"));
        (value, rendered)
    }

    let source = Value::new(vec![item("one"), item("two"), item("three")]);

    let items: Computed<Vec<Computed<String>>> = Computed::from({
        let source = source.clone();
        move |ctx| source.get(ctx).into_iter().map(|(_, c)| c).collect()
    });

    // The left panel: a second reader of the same source, rendering its own DOM.
    let left = source.render_value(|rows| {
        let out = crate::dom_element! { <div /> };
        for (value, _) in rows {
            out.add_child(dom! { <div>{value}</div> });
        }
        out.into()
    });

    // The right panel: the keyed list, each row rendered through its own `render_value`.
    let right = render_list(
        &items,
        |item| item.id(),
        |item| item.render_value(|text| dom! { <div>{text}</div> }),
    );

    let _root = dom! { <div>{left}{right}</div> };

    let errors = log_capture::errors_during(|| {
        source.change(|current| {
            current.remove(1);
        });
    });

    assert!(
        errors.is_empty(),
        "removing one row of three logged {}: {errors:#?}",
        errors.len()
    );
}

/// The same removal driven straight through `keyed_computed_list`, with the row observers
/// dropped the way a reconciler drops them.
///
/// This is the demo's List tab in miniature, and the three things it needs are all load
/// bearing: the source is a `Computed<Vec<Computed<T>>>` keyed on `Computed::id()`, a second
/// subscriber is live on the same source, and a row is removed. The list finds the key gone
/// before whoever renders it has dropped the row's observer, which is the ordinary course of a
/// removal and not a mistake anyone can avoid.
#[test]
fn removing_a_row_with_hand_rolled_observers_is_quiet() {
    fn item(text: &str) -> (Value<String>, Computed<String>) {
        let value = Value::new(text.to_string());
        let rendered = value.map(|text| format!("rendered: {text}"));
        (value, rendered)
    }

    let source = Value::new(vec![item("one"), item("two"), item("three")]);

    let items: Computed<Vec<Computed<String>>> = Computed::from({
        let source = source.clone();
        move |ctx| source.get(ctx).into_iter().map(|(_, c)| c).collect()
    });

    let rows = keyed_computed_list(items, |item| item.id());

    // The second panel, reading the same source. Without it the removal does not reach the
    // departing row before the list has dropped it.
    let _other_sub = source.to_computed().subscribe(|_| {});

    // The rendered list: observe the rows, and each row, dropping a row's observer when the
    // row goes - which is what a reconciler does, and when it does it that matters here.
    let row_subs: Rc<RefCell<HashMap<crate::GraphId, DropResource>>> =
        Rc::new(RefCell::new(HashMap::new()));

    let _rows_sub = rows.subscribe({
        let row_subs = row_subs.clone();
        move |rows| {
            let mut subs = row_subs.borrow_mut();
            let mut kept = HashMap::new();

            for row in rows {
                match subs.remove(&row.key) {
                    Some(existing) => {
                        kept.insert(row.key, existing);
                    }
                    None => {
                        kept.insert(row.key, row.value.subscribe(|_| {}));
                    }
                }
            }

            *subs = kept;
        }
    });

    let errors = log_capture::errors_during(|| {
        source.change(|current| {
            current.remove(1);
        });
    });

    assert!(
        errors.is_empty(),
        "removing one row of three logged {}: {errors:#?}",
        errors.len()
    );
}

/// A row that is still being read as the list moves on without it is still reported.
///
/// The counterpart to the test above: silencing the removal must not silence the thing the
/// message exists for. It's the list that reports it, so "later" means a further update to the
/// list - by which point holding this row really is the caller's doing.
#[test]
fn a_row_read_after_the_list_moves_on_is_reported() {
    let source = Value::new(vec![bob(), frank(30)]);
    let list = keyed_computed_list(source.to_computed(), |item| item.id);

    let stale = transaction(|ctx| list.get(ctx)[0].value.clone());

    let removal = log_capture::errors_during(|| {
        source.set(vec![frank(30)]);
        transaction(|ctx| {
            assert_eq!(stale.get(ctx), bob());
        });
    });
    assert!(
        removal.is_empty(),
        "the first read after removal is the removal itself and must be quiet: {removal:#?}"
    );

    // The list carries on. Anyone still reading the departed row now is doing it on their own.
    let later = log_capture::errors_during(|| {
        for age in 31..34 {
            source.set(vec![frank(age)]);
            transaction(|ctx| {
                assert_eq!(stale.get(ctx), bob());
            });
        }
    });
    assert_eq!(
        later.len(),
        3,
        "a row read across three later updates should report each time: {later:#?}"
    );
}

/// A key that leaves and comes back gets a clean slate.
#[test]
fn a_returning_key_is_not_still_marked_departed() {
    let source = Value::new(vec![bob()]);
    let list = keyed_computed_list(source.to_computed(), |item| item.id);

    let row = transaction(|ctx| list.get(ctx)[0].value.clone());

    source.set(Vec::new());
    transaction(|ctx| {
        assert_eq!(row.get(ctx), bob());
    });

    source.set(vec![bob()]);
    transaction(|ctx| {
        assert_eq!(row.get(ctx), bob());
    });

    // Gone again: this is a fresh departure, so it is quiet again rather than reported.
    let errors = log_capture::errors_during(|| {
        source.set(Vec::new());
        transaction(|ctx| {
            assert_eq!(row.get(ctx), bob());
        });
    });
    assert!(
        errors.is_empty(),
        "a key that left, returned and left again reported on its second departure: {errors:#?}"
    );
}
