use flatbt::prelude::*;

use NodeResult::{Failure, Success};

#[derive(Default)]
struct World {
    turn: u32,
    begun: u32,
    attempts: u32,
    succeeds: bool,
}

impl BtClock for World {
    type Instant = u32;
    type Duration = u32;
    fn now(&self) -> u32 {
        self.turn
    }
}

/// The leaves before a running child in a sequence, counted. A fresh tree
/// replays them; a restored one doesn't.
fn begin(world: &mut World) -> NodeResult<&'static str> {
    world.begun += 1;
    Success
}

fn forever(_: &mut World) -> NodeResult<&'static str> {
    NodeResult::Running("busy")
}

fn attempt(world: &mut World) -> NodeResult<&'static str> {
    world.attempts += 1;
    if world.succeeds { Success } else { Failure }
}

fn round_trip<Context, Act, Node: BtNode<Context, Act>>(
    tree: &Node,
    state: &BtState<Node, Context, Act>,
    into: &mut BtState<Node, Context, Act>,
) where
    Node::State: Clone + serde::Serialize + serde::de::DeserializeOwned,
    Node::Memory: Clone + serde::Serialize + serde::de::DeserializeOwned,
{
    let _ = tree;
    let text = serde_json::to_string(&state.snapshot()).unwrap();
    into.restore(serde_json::from_str(&text).unwrap()).unwrap();
}

/// The case a blackboard can't cover: the stage lives in the cursor.
#[test]
fn a_sequence_continues_its_stage_instead_of_replaying_it() {
    let tree = seq((leaf(begin), leaf(forever)));
    let (mut state, mut world) = (BtState::new(&tree), World::default());
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy")
    );
    assert_eq!(world.begun, 1);
    let mut restored = BtState::new(&tree);
    round_trip(&tree, &state, &mut restored);
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy")
    );
    assert_eq!(world.begun, 1, "the first leaf didn't run again");
    // Without the snapshot it does, which is the whole point.
    let mut fresh = BtState::new(&tree);
    let _ = update(&tree, &mut fresh, &mut world, EntryMode::Evaluate);
    assert_eq!(world.begun, 2);
}

#[test]
fn a_timeout_keeps_its_deadline_and_a_cooldown_its_memory() {
    let tree = seq((cooldown(10, leaf(attempt)), timeout(3, leaf(forever))));
    let mut state = BtState::new(&tree);
    let mut world = World {
        succeeds: true,
        ..Default::default()
    };
    world.turn = 5;
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy")
    );
    let mut restored = BtState::new(&tree);
    round_trip(&tree, &state, &mut restored);
    world.turn = 7;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy"),
        "still inside the span that began at 5"
    );
    world.turn = 8;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        Failure,
        "the deadline travelled, so it didn't restart at the load"
    );
    // Memory travelled too: the cooldown that began at 5 still refuses.
    world.turn = 9;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        Failure
    );
    assert_eq!(world.attempts, 1);
    world.turn = 15;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy")
    );
    assert_eq!(world.attempts, 2);
}

struct Choose;
impl BtNode<World, &'static str, &mut Option<u32>> for Choose {
    type State = ();
    type Memory = ();
    fn update(
        &self,
        _: &mut (),
        _: &mut (),
        world: &mut World,
        out: &mut Option<u32>,
        _: Entry<'_>,
    ) -> NodeResult<&'static str> {
        *out = Some(world.turn);
        Success
    }
}

struct Report;
impl BtNode<World, &'static str, &u32> for Report {
    type State = ();
    type Memory = ();
    fn update(
        &self,
        _: &mut (),
        _: &mut (),
        world: &mut World,
        chosen: &u32,
        _: Entry<'_>,
    ) -> NodeResult<&'static str> {
        world.attempts = *chosen;
        NodeResult::Running("busy")
    }
}

#[test]
fn repeat_counters_and_scope_locals_travel() {
    // A repeat whose child occupies the agent between tries, so the counter
    // is live state rather than something one update finishes.
    let tree = repeat(3, seq((leaf(attempt), action_wait(2, |_: &World| "aim"))));
    let mut state = BtState::new(&tree);
    let mut world = World {
        succeeds: true,
        ..Default::default()
    };
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Evaluate),
        NodeResult::Running("aim")
    );
    world.turn = 2;
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Evaluate),
        NodeResult::Running("aim")
    );
    assert_eq!(world.attempts, 2);
    let mut restored = BtState::new(&tree);
    round_trip(&tree, &state, &mut restored);
    world.turn = 4;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        NodeResult::Running("aim")
    );
    world.turn = 6;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        Success
    );
    assert_eq!(world.attempts, 3, "one try remained, not three");

    #[derive(Default, Clone, serde::Serialize, serde::Deserialize)]
    struct Locals {
        chosen: Option<u32>,
    }
    let tree = scope::<Locals, _>(seq((
        bind(Choose, write(|s: &mut Locals| &mut s.chosen)),
        Report.with(read(|s: &Locals| s.chosen.as_ref())),
    )));
    let mut state = BtState::new(&tree);
    let mut world = World {
        turn: 41,
        ..Default::default()
    };
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy")
    );
    assert_eq!(world.attempts, 41);
    let mut restored = BtState::new(&tree);
    round_trip(&tree, &state, &mut restored);
    world.turn = 99;
    world.attempts = 0;
    assert_eq!(
        update(&tree, &mut restored, &mut world, EntryMode::Evaluate),
        NodeResult::Running("busy")
    );
    assert_eq!(
        world.attempts, 41,
        "the local travelled; it wasn't chosen again"
    );
}

#[test]
fn a_snapshot_from_another_tree_is_refused_with_nothing_applied() {
    let tree = seq((leaf(begin), leaf(forever)));
    let changed = seq((leaf(begin), leaf(forever), leaf(forever)));
    let mut state = BtState::new(&tree);
    let mut world = World::default();
    let _ = update(&tree, &mut state, &mut world, EntryMode::Evaluate);
    // Same node count, different shape: a selector isn't a sequence.
    let reshaped = select((leaf(begin), leaf(forever)));
    let text = serde_json::to_string(&state.snapshot()).unwrap();
    let mut target = BtState::new(&reshaped);
    let refused = target.restore(serde_json::from_str(&text).unwrap());
    assert!(
        matches!(refused, Err(SnapshotError::DifferentTree { .. })),
        "{refused:?}"
    );
    assert!(!target.is_running(), "nothing was applied");
    let _ = changed;
    // A version this build doesn't read is refused the same way.
    let mut value: serde_json::Value = serde_json::from_str(&text).unwrap();
    value["version"] = serde_json::json!(99);
    let mut target = BtState::new(&tree);
    assert!(matches!(
        target.restore(serde_json::from_value(value).unwrap()),
        Err(SnapshotError::Version { saved: 99, .. })
    ));
    assert!(!target.is_running());
}
