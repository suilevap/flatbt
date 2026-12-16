use NodeResult::{Failure, Success};

/// `Running` for a tree that decides nothing; see `NodeResult::RUNNING`.
#[allow(non_upper_case_globals)]
const Running: NodeResult = NodeResult::RUNNING;
use flatbt::scope::{Read, WithParams, Write, bind, no_params, params, read, scope, write};
use flatbt::{
    BtNode, BtState, Entry, EntryMode, NodeResult, action, leaf, leaf_with, select, seq, update,
};

#[path = "../examples/support/scoped_params.rs"]
mod support;
#[path = "../examples/support/wait_frames.rs"]
mod wait;
use support::*;

#[derive(Default)]
struct PatrolLocals {
    walk_pos: Option<Vector2>,
    door_pos: Option<Vector2>,
}

fn world() -> World {
    World {
        next_patrol: Vector2(1.0, 2.0),
        visible_door: Vector2(8.0, 9.0),
        looked_at: Vec::new(),
        walked_to: Vec::new(),
        selections: 0,
    }
}

#[test]
fn named_bindings_distinguish_equal_types_and_survive_producer_and_consumer_suspension() {
    let tree = scope::<PatrolLocals, _>(seq((
        bind(
            GetNextPatrolPos,
            write(|s: &mut PatrolLocals| &mut s.walk_pos),
        ),
        bind(
            GetVisibleDoorPos,
            write(|s: &mut PatrolLocals| &mut s.door_pos),
        ),
        LookAt.with(read(|s: &PatrolLocals| s.door_pos.as_ref())),
        no_params(wait::wait_frames(1)),
        action(Walk).with(read(|s: &PatrolLocals| s.walk_pos.as_ref())),
    )));
    let mut first: BtState<_, _> = BtState::new(&tree);
    let mut second: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut first, &mut world, EntryMode::Resume),
        Running
    );
    world.next_patrol = Vector2(3.0, 4.0);
    assert_eq!(
        update(&tree, &mut second, &mut world, EntryMode::Resume),
        Running
    );
    for state in [&mut first, &mut second] {
        assert_eq!(
            update(&tree, state, &mut world, EntryMode::Evaluate),
            Running
        );
        assert_eq!(update(&tree, state, &mut world, EntryMode::Resume), Running);
        assert_eq!(update(&tree, state, &mut world, EntryMode::Resume), Success);
    }
    assert_eq!(world.looked_at, [world.visible_door, world.visible_door]);
    assert_eq!(world.walked_to, [Vector2(1.0, 2.0), Vector2(3.0, 4.0)]);
    assert_eq!(world.selections, 4);
    assert_eq!(
        update(&tree, &mut first, &mut world, EntryMode::Resume),
        Running
    );
    assert_eq!(world.selections, 5);
}

#[test]
fn the_same_node_accepts_a_different_field_and_an_unrelated_scope_layout() {
    #[derive(Default)]
    struct Other {
        destination: Option<Vector2>,
        unused: usize,
    }
    let tree = seq((
        scope::<PatrolLocals, _>(seq((
            bind(
                GetNextPatrolPos,
                write(|s: &mut PatrolLocals| &mut s.walk_pos),
            ),
            bind(LookAt, read(|s: &PatrolLocals| s.walk_pos.as_ref())),
        ))),
        scope::<Other, _>(seq((
            bind(GetNextPatrolPos, write(|s: &mut Other| &mut s.destination)),
            bind(
                LookAt,
                read(|s: &Other| {
                    let _ = s.unused;
                    s.destination.as_ref()
                }),
            ),
        ))),
    ));
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert_eq!(world.looked_at, [world.next_patrol, world.next_patrol]);
}

#[test]
fn a_node_can_request_an_input_and_a_different_output_of_the_same_type() {
    struct Offset;
    impl BtNode<World, (), (&Vector2, &mut Option<Vector2>)> for Offset {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut World,
            (input, output): (&Vector2, &mut Option<Vector2>),
            _: Entry<'_>,
        ) -> NodeResult {
            *output = Some(Vector2(input.0 + 5.0, input.1 + 6.0));
            Success
        }
    }
    let tree = scope::<PatrolLocals, _>(seq((
        bind(
            GetNextPatrolPos,
            write(|s: &mut PatrolLocals| &mut s.walk_pos),
        ),
        bind(
            Offset,
            params::<(Read<Vector2>, Write<Option<Vector2>>), _, _>(|s: &mut PatrolLocals| {
                Some((s.walk_pos.as_ref()?, &mut s.door_pos))
            }),
        ),
        bind(LookAt, read(|s: &PatrolLocals| s.door_pos.as_ref())),
    )));
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert_eq!(world.looked_at, [Vector2(6.0, 8.0)]);
}

#[test]
fn missing_input_fails_the_branch_without_calling_the_consumer() {
    let tree = select((
        scope::<PatrolLocals, _>(bind(LookAt, read(|s: &PatrolLocals| s.door_pos.as_ref()))),
        leaf(|world: &mut World| {
            world.selections += 1;
            Success
        }),
    ));
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert!(world.looked_at.is_empty());
    assert_eq!(world.selections, 1);
}

#[test]
fn failed_candidates_keep_writes_to_the_shared_enclosing_scope() {
    struct Increment;
    impl BtNode<(), (), &mut usize> for Increment {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut (),
            value: &mut usize,
            _: Entry<'_>,
        ) -> NodeResult {
            *value += 1;
            Failure
        }
    }
    struct AssertTwo;
    impl BtNode<(), (), &usize> for AssertTwo {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut (),
            value: &usize,
            _: Entry<'_>,
        ) -> NodeResult {
            assert_eq!(*value, 2);
            Success
        }
    }
    let tree = scope::<usize, _>(select((
        bind(Increment, write(|n: &mut usize| n)),
        seq((
            no_params(wait::wait_frames(1)),
            bind(AssertTwo, read(|n: &usize| Some(n))),
        )),
    )));
    let mut state: BtState<_, _> = BtState::new(&tree);
    assert_eq!(
        update(&tree, &mut state, &mut (), EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut (), EntryMode::Evaluate),
        Success
    );
}

#[test]
fn macro_binds_ordered_inputs_and_outputs_and_keeps_definition_captures() {
    struct Offset(f32);
    impl BtNode<World, (), (&Vector2, &mut Option<Vector2>)> for Offset {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut World,
            (input, output): (&Vector2, &mut Option<Vector2>),
            _: Entry<'_>,
        ) -> NodeResult {
            *output = Some(Vector2(input.0 + self.0, input.1));
            Success
        }
    }
    struct Compare;
    impl BtNode<World, (), (&Vector2, &Vector2)> for Compare {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut World,
            (a, b): (&Vector2, &Vector2),
            _: Entry<'_>,
        ) -> NodeResult {
            assert_eq!(b.0 - a.0, 10.0);
            Success
        }
    }
    let constructed = std::cell::Cell::new(0);
    let offset = 10.0;
    let tree = scope! {
        let walk_pos: Vector2 = { constructed.set(constructed.get() + 1); |world: &mut World| world.next_patrol };
        let door_pos: Vector2;
        sequence {
            Offset(offset).with(walk_pos, out door_pos);
            Compare.with(walk_pos, door_pos);
            LookAt.with(door_pos);
            wait::wait_frames(1);
            action(Walk).with(walk_pos);
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Evaluate),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert_eq!(constructed.get(), 1);
    assert_eq!(world.looked_at, [Vector2(11.0, 2.0)]);
    assert_eq!(world.walked_to, [Vector2(1.0, 2.0)]);
}

#[test]
fn a_leading_with_binds_the_whole_node_after_it() {
    struct Offset;
    impl BtNode<World, (), (&Vector2, &mut Option<Vector2>)> for Offset {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut World,
            (input, output): (&Vector2, &mut Option<Vector2>),
            _: Entry<'_>,
        ) -> NodeResult {
            *output = Some(Vector2(input.0 + 10.0, input.1));
            Success
        }
    }
    let tree = scope! {
        let walk_pos: Vector2 = |world: &mut World| world.next_patrol;
        let door_pos: Vector2;
        sequence {
            with(walk_pos, out door_pos) Offset;
            // Everything up to `;` is the bound node, however long.
            with(door_pos) seq((
                LookAt,
                LookAt,
            ));
            action(Walk).with(walk_pos);
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert_eq!(world.looked_at, [Vector2(11.0, 2.0), Vector2(11.0, 2.0)]);
    assert_eq!(world.walked_to, [Vector2(1.0, 2.0)]);
}

// A local that can't be written down, which `serde` asks every local to be.
#[cfg(not(feature = "serde"))]
#[test]
fn nested_branch_scopes_release_children_before_locals_on_preemption_reset_and_completion() {
    use std::sync::{Arc, Mutex};
    type Log = Arc<Mutex<Vec<&'static str>>>;
    struct Resource(Log, &'static str);
    impl Drop for Resource {
        fn drop(&mut self) {
            self.0.lock().unwrap().push(self.1);
        }
    }
    struct Context {
        urgent: bool,
        done: bool,
        log: Log,
    }
    struct Pending;
    impl BtNode<Context, (), &Resource> for Pending {
        type State = Option<Resource>;
        type Memory = ();
        fn update(
            &self,
            state: &mut Self::State,
            _: &mut (),
            ctx: &mut Context,
            _: &Resource,
            _: Entry<'_>,
        ) -> NodeResult {
            state.get_or_insert_with(|| Resource(ctx.log.clone(), "child"));
            if ctx.done { Success } else { Running }
        }
    }
    let tree = scope! {
        let outer: Resource = |ctx: &mut Context| Resource(ctx.log.clone(), "outer");
        select {
            scope! {
                let local: Resource = |ctx: &mut Context| Resource(ctx.log.clone(), "candidate");
                sequence {
                    flatbt::check(|ctx: &Context| ctx.urgent);
                    Pending.with(local);
                }
            };
            scope! {
                let local: Resource = |ctx: &mut Context| Resource(ctx.log.clone(), "saved");
                sequence { Pending.with(local); }
            };
        }
    };
    let log = Log::default();
    let mut ctx = Context {
        urgent: false,
        done: false,
        log: log.clone(),
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Evaluate),
        Running
    );
    assert_eq!(*log.lock().unwrap(), ["candidate", "candidate"]);
    ctx.urgent = true;
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Evaluate),
        Running
    );
    assert_eq!(
        *log.lock().unwrap(),
        ["candidate", "candidate", "child", "saved"]
    );
    state.reset();
    assert_eq!(
        *log.lock().unwrap(),
        [
            "candidate",
            "candidate",
            "child",
            "saved",
            "child",
            "candidate",
            "outer"
        ]
    );
    log.lock().unwrap().clear();
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    ctx.done = true;
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Success
    );
    assert_eq!(*log.lock().unwrap(), ["child", "candidate", "outer"]);
    log.lock().unwrap().clear();
    ctx.done = false;
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    drop(state);
    assert_eq!(*log.lock().unwrap(), ["child", "candidate", "outer"]);
}

#[test]
fn bindings_support_more_than_three_ordered_inputs_and_outputs() {
    struct Combine;
    impl
        BtNode<
            World,
            (),
            (
                &Vector2,
                &Vector2,
                &Vector2,
                &mut Option<Vector2>,
                &mut Option<Vector2>,
            ),
        > for Combine
    {
        type State = ();
        type Memory = ();

        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            _: &mut World,
            (a, b, c, first, second): (
                &Vector2,
                &Vector2,
                &Vector2,
                &mut Option<Vector2>,
                &mut Option<Vector2>,
            ),
            _: Entry<'_>,
        ) -> NodeResult {
            *first = Some(Vector2(a.0, b.1));
            *second = Some(Vector2(b.0 + c.0, a.1 + c.1));
            Success
        }
    }

    let tree = scope! {
        let walk_pos: Vector2 = |world: &mut World| world.next_patrol;
        let door_pos: Vector2;
        let first: Vector2;
        let second: Vector2;
        sequence {
            GetVisibleDoorPos.with(out door_pos);
            Combine.with(door_pos, walk_pos, door_pos, out first, out second);
            LookAt.with(first);
            LookAt.with(second);
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert_eq!(world.looked_at, [Vector2(8.0, 2.0), Vector2(9.0, 18.0)]);
}

struct GetNextPatrolPos;
impl BtNode<World, (), &mut Option<Vector2>> for GetNextPatrolPos {
    type State = ();
    type Memory = ();

    fn update(
        &self,
        _: &mut (),
        _: &mut (),
        world: &mut World,
        output: &mut Option<Vector2>,
        _: Entry<'_>,
    ) -> NodeResult {
        *output = Some(world.next_patrol);
        world.selections += 1;
        NodeResult::Success
    }
}

struct GetVisibleDoorPos;
impl BtNode<World, (), &mut Option<Vector2>> for GetVisibleDoorPos {
    type State = bool;
    type Memory = ();

    fn update(
        &self,
        started: &mut bool,
        _: &mut (),
        world: &mut World,
        output: &mut Option<Vector2>,
        _: Entry<'_>,
    ) -> NodeResult {
        // Suspend before producing the value.
        if !*started {
            *started = true;
            return NodeResult::RUNNING;
        }
        *output = Some(world.visible_door);
        world.selections += 1;
        NodeResult::Success
    }
}

#[test]
fn selector_revalidates_children_without_recomputing_function_locals() {
    struct Context {
        next: u32,
        prefer_first: bool,
        init_order: Vec<&'static str>,
        visits: Vec<(u32, EntryMode, usize)>,
    }
    fn first(ctx: &mut Context) -> u32 {
        ctx.init_order.push("first");
        ctx.next
    }
    struct Visit;
    impl BtNode<Context, (), &u32> for Visit {
        type State = usize;
        type Memory = ();
        fn update(
            &self,
            count: &mut usize,
            _: &mut (),
            ctx: &mut Context,
            input: &u32,
            entry: Entry<'_>,
        ) -> NodeResult {
            *count += 1;
            ctx.visits.push((*input, entry.mode(), *count));
            if *count < 3 { Running } else { Success }
        }
    }
    let tree = scope! {
        let a: u32 = first;
        let b: u32 = |ctx: &mut Context| {
            ctx.init_order.push("second");
            ctx.next + 10
        };
        select {
            sequence {
                flatbt::check(|ctx: &Context| ctx.prefer_first);
                Visit.with(a);
            }
            sequence { Visit.with(b); }
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut ctx = Context {
        next: 1,
        prefer_first: false,
        init_order: Vec::new(),
        visits: Vec::new(),
    };
    assert!(ctx.init_order.is_empty());
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    ctx.next = 100;
    ctx.prefer_first = true;
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Evaluate),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Success
    );
    assert_eq!(ctx.init_order, ["first", "second"]);
    assert_eq!(
        ctx.visits,
        [
            (11, EntryMode::Evaluate, 1),
            (11, EntryMode::Resume, 2),
            (1, EntryMode::Evaluate, 1),
            (1, EntryMode::Resume, 2),
            (1, EntryMode::Resume, 3),
        ]
    );
    assert_eq!(
        update(&tree, &mut state, &mut ctx, EntryMode::Resume),
        Running
    );
    assert_eq!(ctx.init_order, ["first", "second", "first", "second"]);
    assert_eq!(ctx.visits.last(), Some(&(100, EntryMode::Evaluate, 1)));
}

#[test]
fn action_callbacks_reborrow_mixed_parameters_without_copying_the_output() {
    struct Double;
    impl flatbt::BtAction<Vec<u32>, (), (&u32, &mut Option<u32>)> for Double {
        type State = bool;
        fn start(
            &self,
            _: &mut Vec<u32>,
            (input, output): (&u32, &mut Option<u32>),
        ) -> Option<bool> {
            *output = Some(*input);
            Some(false)
        }
        fn is_in_progress(&self, done: &bool, _: &Vec<u32>, _: (&u32, &mut Option<u32>)) -> bool {
            !done
        }
        fn tick(
            &self,
            done: &mut bool,
            _: &mut Vec<u32>,
            (input, output): (&u32, &mut Option<u32>),
        ) {
            *output = Some(*input * 2);
            *done = true;
        }
        fn complete(
            &self,
            _: &mut bool,
            trace: &mut Vec<u32>,
            (_, output): (&u32, &mut Option<u32>),
        ) -> bool {
            trace.push(output.unwrap());
            true
        }
    }
    let tree = scope! {
        let input: u32 = |_: &mut Vec<u32>| 7;
        let output: u32;
        sequence { action(Double).with(input, out output); }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut trace = Vec::new();
    assert_eq!(
        update(&tree, &mut state, &mut trace, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut trace, EntryMode::Resume),
        Success
    );
    assert_eq!(trace, [14]);
}

#[test]
fn scope_keeps_constructor_arguments_and_node_expressions_as_ordinary_rust() {
    struct Mark {
        position: Vector2,
    }
    impl BtNode<World> for Mark {
        type State = ();
        type Memory = ();
        fn update(
            &self,
            _: &mut (),
            _: &mut (),
            world: &mut World,
            _: (),
            _: Entry<'_>,
        ) -> NodeResult {
            world.looked_at.push(self.position);
            Success
        }
    }
    let frames = 1;
    let constructions = std::cell::Cell::new(0);
    let tree = scope! {
        let frames: Vector2 = |world: &mut World| world.next_patrol;
        sequence {
            Mark { position: Vector2(5.0, 6.0) };
            {
                constructions.set(constructions.get() + 1);
                wait::wait_frames(frames)
            };
            support::LookAt.with(frames);
            leaf(|world: &mut World| {
                world.selections += 1;
                Success
            });
        }
    };
    assert_eq!(constructions.get(), 1);
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut world = world();
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Running
    );
    assert_eq!(
        update(&tree, &mut state, &mut world, EntryMode::Resume),
        Success
    );
    assert_eq!(world.looked_at, [Vector2(5.0, 6.0), world.next_patrol]);
    assert_eq!(world.selections, 1);
    assert_eq!(constructions.get(), 1);
}

#[test]
fn initializers_run_once_per_invocation() {
    struct Counter {
        inits: u32,
        steps: u32,
    }
    let tree = scope! {
        let start: u32 = |counter: &mut Counter| {
            counter.inits += 1;
            counter.steps
        };
        sequence {
            leaf_with(|counter: &mut Counter, start: &u32| {
                counter.steps += 1;
                if counter.steps < *start + 3 {
                    NodeResult::RUNNING
                } else {
                    NodeResult::Success
                }
            })
            .with(start);
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut counter = Counter { inits: 0, steps: 0 };
    for mode in [EntryMode::Evaluate, EntryMode::Resume, EntryMode::Evaluate] {
        let _ = update(&tree, &mut state, &mut counter, mode);
    }
    assert_eq!(counter.inits, 1);
    assert!(!state.is_running());
    // A new invocation initializes again.
    let _ = update(&tree, &mut state, &mut counter, EntryMode::Evaluate);
    assert_eq!(counter.inits, 2);
}

#[test]
fn a_failing_initializer_fails_the_scope_without_entering_it() {
    #[derive(Default)]
    struct Locals {
        value: Option<u32>,
    }
    let tree = scope::<Locals, _>(leaf(|entered: &mut bool| {
        *entered = true;
        NodeResult::Success
    }))
    .init((bind(
        leaf_with(|_: &mut bool, _: &mut Option<u32>| NodeResult::Failure),
        write(|locals: &mut Locals| &mut locals.value),
    ),));
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut entered = false;
    assert_eq!(
        update(&tree, &mut state, &mut entered, EntryMode::Evaluate),
        NodeResult::Failure
    );
    assert!(!entered);
}

#[test]
fn a_scope_hands_what_it_is_given_to_its_initializers() {
    let tree = scope! {
        let target: u32 = |trace: &mut Vec<u32>| trace.len() as u32 + 5;
        sequence {
            scope! {
                // Reads what the scope was given; the other reads the context.
                let doubled: u32 = |_: &mut Vec<u32>, target: &u32| target * 2;
                let seen: u32 = |trace: &mut Vec<u32>| trace.len() as u32;
                sequence {
                    leaf_with(|trace: &mut Vec<u32>, (doubled, seen): (&u32, &u32)| {
                        trace.push(*doubled);
                        trace.push(*seen);
                        NodeResult::Success
                    })
                    .with(doubled, seen);
                }
            }
            .with(target);
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut trace = Vec::new();
    assert_eq!(
        update(&tree, &mut state, &mut trace, EntryMode::Evaluate),
        Success
    );
    assert_eq!(trace, [10, 0]);
}

#[test]
fn a_scope_copies_its_parameters_once_per_invocation() {
    struct Walker {
        goal: u32,
        walked_to: Vec<u32>,
    }
    let tree = scope! {
        let goal: u32 = |walker: &mut Walker| walker.goal;
        sequence {
            scope! {
                let to: u32 = |_: &mut Walker, goal: &u32| *goal;
                sequence {
                    leaf_with(|walker: &mut Walker, to: &u32| {
                        walker.walked_to.push(*to);
                        NodeResult::RUNNING
                    })
                    .with(to);
                }
            }
            .with(goal);
        }
    };
    let mut state: BtState<_, _> = BtState::new(&tree);
    let mut walker = Walker {
        goal: 3,
        walked_to: Vec::new(),
    };
    let _ = update(&tree, &mut state, &mut walker, EntryMode::Evaluate);
    walker.goal = 9;
    let _ = update(&tree, &mut state, &mut walker, EntryMode::Evaluate);
    assert_eq!(walker.walked_to, [3, 3], "kept while running");
    state.reset();
    let _ = update(&tree, &mut state, &mut walker, EntryMode::Evaluate);
    assert_eq!(walker.walked_to, [3, 3, 9], "a new invocation copies again");
}
