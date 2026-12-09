# FlatBT

Experimental Rust behavior tree runtime. Static dispatch, resumable execution,
inline state. No runtime heap allocation; application-owned state may allocate.
API unstable.

## Install

Packages are unpublished. Use a local checkout:

```toml
[dependencies]
flatbt = { path = "../FlatBT" }
```

One crate with no dependencies: the runtime, basic composition, actions,
`choose!` and `scope!`. `no_std` and allocation-free with default features off;
see [Advanced configuration](#advanced-configuration). Import the tree
authoring API:

```rust
use flatbt::prelude::*;
```

## Think, then act

`Blackboard` is the AI's representation of the world, plus its reasoning. The
application gathers facts into `observed`; the tree reads those facts and records
rejected options, estimates, and plans separately. Proposing a shot never reduces
observed ammunition. The driver applies **the final returned `Act`** to the world;
a later observation reports what actually happened. `Failure` and branch
replacement preserve reasoning and node-memory writes.

This is the shared contract of all node, control, action, order, and scope
builders. An inner node's act is a proposal; a parent can discard it.

```rust
use flatbt::prelude::*;

struct Observed { ammo: u32 }
struct Blackboard { observed: Observed, rejected_options: u32 }
enum Act { Fire, Reload }
struct World { ammo: u32 }

let tree = select((
    leaf(|bb: &mut Blackboard| {
        if bb.observed.ammo == 0 {
            bb.rejected_options += 1; // Record a rejected option.
            NodeResult::Failure
        } else {
            NodeResult::Running(Act::Fire)
        }
    }),
    leaf(|_: &mut Blackboard| NodeResult::Running(Act::Reload)),
));
let mut state = BtState::new(&tree);
let mut world = World { ammo: 0 };
let mut bb = Blackboard {
    observed: Observed { ammo: world.ammo }, // Gather facts before thinking.
    rejected_options: 0,
};

let act = update(&tree, &mut state, &mut bb, EntryMode::Evaluate).act();
assert_eq!(bb.rejected_options, 1); // The rejected option left a thought.
assert_eq!(bb.observed.ammo, 0);
assert_eq!(world.ammo, 0);        // Thinking spent and loaded no ammunition.

// The driver applies only the final act to the actual world.
match act {
    Some(Act::Fire) => world.ammo -= 1,
    Some(Act::Reload) => world.ammo = 3,
    None => {}
}
assert_eq!(world.ammo, 3);
assert_eq!(bb.observed.ammo, 0); // Still the observation from before the act.

bb.observed = Observed { ammo: world.ammo }; // Gather the outcome next time.
assert_eq!(bb.observed.ammo, 3);
assert_eq!(bb.rejected_options, 1); // Refreshing facts preserves reasoning.
```

Run [thinking](examples/thinking.rs) to see a rejected shot retain its reason,
a final act change ammunition, and a fresh observation report the outcome. The
same separation is used by the [acts](examples/acts.rs) and Bevy examples.

## Run a tree

One immutable tree can serve multiple agents. Each owns a `BtState` bound to that
tree. The tree must outlive its states. `update` rejects a different root.
A driver that cannot keep a `BtState` beside the tree it borrows, such as an ECS
component, holds an `Option<Tree::State>` and a `Tree::Memory` itself and calls
`update_slot`.

| Event | State lifetime |
| --- | --- |
| `Running` | Preserve state for the next update. |
| `Success` / `Failure` | Drop invocation state. Next update starts fresh. |
| `state.reset()` or Drop | Drop saved state and descendants. Reset keeps the root binding. |

A node that must remember across invocations, such as when it last ran, keeps
it in its `Memory` instead: kept for every node, running or not, for the life
of the `BtState`, and dropped only by `state.forget()` or Drop. A write by a
candidate that is then rejected stays. Nodes without memory use `()`, and a
tree of them keeps none.

| Control | Behavior | On `Evaluate` |
| --- | --- | --- |
| `seq((...))` | Run in order; fail on first Failure. Empty sequence succeeds. | Continue the active child. |
| `select((...))` | Try in order; stop on Success or Running. Empty selector fails. | Scan from child zero. |
| `guard(cond, child)` | Run `child` while `cond` holds; fail otherwise. | Recheck `cond`, as on `Resume`. |

`Resume` follows the saved path. Fresh invocations always receive `Evaluate`.
A resumed child that fails hands off to the next child below it, never back to
one above: `Resume` skips `begin()`, so the children above were never consulted
this update, and reconsidering them is the caller's to ask for. A caller that
wants it can re-enter with `Evaluate` when a resumed update fails.
A `check` in a `seq` is asked only on entry; to end a running child when a
condition stops holding, wrap the child in `guard`.
A completed child can be followed by another child in the same update.
During revalidation, a failed candidate preserves the old branch; a new Running
candidate replaces it and drops its state.

## What a tree decides

An update says whether the invocation ended, and if it did not, what the agent
is now *doing*. That is the payload of `Running`:

```rust
enum NodeResult<A = ()> { Success, Failure, Running(A) }
```

So an act cannot exist without something running, and nothing can run without
saying what it is doing — both by type, not by convention. A tree that finished
is not doing anything, and `Success` carries nothing.

```rust
#[derive(Debug, PartialEq)]
enum Act { MoveTo(f32), Reloading }

fn fighter() -> impl BtNode<Fighter, Act> {          // `Act` unifies; never written out
    select((
        seq((check(|f: &Fighter| f.observed.ammo == 0), action(Reload))),
        action(Chase),
    ))
}

let doing = update(&tree, &mut state, &mut fighter, EntryMode::Evaluate).act();
assert_eq!(doing, Some(Act::MoveTo(120.0)));
```

An action says it in `tick`, which is asked on every update it is still in
progress — so a long action follows a moving target, restating where it is going
without ending:

```rust
impl BtAction<Fighter, Act> for Chase {
    type State = ();
    fn start(&self, _: &mut Fighter, _: ()) -> Option<()> { Some(()) }
    fn is_in_progress(&self, _: &(), f: &Fighter, _: ()) -> bool { !f.arrived() }
    fn tick(&self, _: &mut (), f: &mut Fighter, _: ()) -> Act { Act::MoveTo(f.observed.player) }
}
```

Nodes that never occupy the agent never name the act type: `check` stays generic
over it, and so does any node that only succeeds or fails. The type therefore
unifies from the nodes that do decide, and appears in the tree's signature
without being declared anywhere else.

A tree whose nodes decide nothing uses the default act type, `()`. Say so where
the state is made — `BtState<_, _>` — and write `NodeResult::RUNNING` for a
running update that has nothing to report.

The act is what a driver applies to the world. Nothing in the tree touches it
after the update returns, so it is also what a driver can store, compare against
last update's, or hand to whatever carries decisions out.

Nothing constrains the act type either — it is only carried. An enum keeps the
whole vocabulary in one place and allocates nothing; a `Box<dyn Act>` whose
implementations apply themselves leaves the driver with no `match` at all, and a
new kind of order becomes a new type rather than an edit to an existing file, at
the price of an allocation per deciding update:

```rust,ignore
match update(&tree, &mut state, &mut guard, EntryMode::Evaluate).act() {
    Some(Act::WalkTo(to)) => world.step_towards(to),   // enum
    ..
}

match update(&tree, &mut state, &mut guard, EntryMode::Evaluate).act() {
    Some(act) => act.apply(&mut world),                // Box<dyn Act>
    None => {}
}
```

The [acts](examples/acts.rs) and [acts_dyn](examples/acts_dyn.rs) examples are
the same guard and the same tree in both forms, and print the same trace.

## Tree and state layout

Full diagram: [tree and state](docs/design/tree-state.md).

- Tree = one nested Rust value: generic controls own tuples of child defs.
  Static dispatch. One tree, many agents.
- Each `BtState` borrows the tree, owns `Option<Tree::State>` inline:
  nested structs/enums, one value, no runtime frames.
- Control = policy state + one-active-child enum. Child size ≈ largest
  alternative + tag/align, not the sum.
- Resume borrows saved state in place. Fresh candidate = temp stack space;
  Running moves in, drops the old branch. User state may heap-alloc.

## Choose a branch

Node definitions are built once, in arm order. Evaluate repeats
the match; Resume keeps the saved arm. The selected result is returned directly,
without fallback.

```rust,ignore
use flatbt::prelude::*;

let tree = choose!(|bb: &Blackboard| match bb.order {
    Order::Move => MoveNode,
    Order::Attack => AttackNode,
    Order::Idle => IdleNode,
});
```

Arm definitions cannot use `bb` or match bindings. Read update-time inputs inside
the node. See the [choice example](examples/choose.rs).

### In a computed order

`order_by(order, children)` makes `select` and `seq` visit their children in
an order computed at run time. The control keeps its meaning: `select` tries
them in that order until one succeeds, `seq` runs them all in that order.

| Order | Visits children |
| --- | --- |
| `by_score(\|bb: &Blackboard, index\| score)` | Highest score first. `.inertia(x)` favours the running child. |
| `shuffled(rng)` | In a random order. |
| `weighted(rng, \|bb: &Blackboard, index\| weight)` | In a random order drawn by weight. |

| Composition | Shorthand |
| --- | --- |
| `select(order_by(by_score(score), children))` | `utility(score, children)` |
| `select(order_by(shuffled(rng), children))` | `random_select(rng, children)` |
| `select(order_by(weighted(rng, weight), children))` | `weighted_select(rng, weight, children)` |
| `seq(order_by(shuffled(rng), children))` | `shuffle_seq(rng, children)` |

The shorthands are exactly their compositions. Anything else, such as
`seq(order_by(by_score(score), children))` to run every child best first, or a
score order with `.inertia(x)`, is written out.

The order is computed again whenever the control goes back to its first child
under `Evaluate`: `select` does on every `Evaluate`, so a better-scoring child
preempts the running one, and `seq` does only while still on its first child.
`Resume` never reorders.

- Scores: higher goes first; a tie keeps the running child, then goes to the
  lower index; NaN leaves a child out. Integer scores give a dynamic priority.
  `inertia` is added to the running child's score.
- Random orders draw from a generator the blackboard owns, `rng: Fn(&mut Blackboard) ->
  u32`, once per position, so tests stay deterministic. When `Evaluate`
  restarts a pass they keep the running child first, so a random choice holds
  while it runs; the rest is drawn afresh. A weight that is not positive leaves
  its child out.
- At most 64 children; more fails to build. Custom orders implement `BtOrder`,
  whose `next` gets a `Pass`: the children left and the one still running.

`per_child!` writes a value next to each child -- a score, a weight -- and
returns the per-child function and the children, for any order:

```rust,ignore
let (score, combat) = per_child!(|bb: &Guard| {
    bb.threat       => action(Fight),
    1.0 - bb.health => action(Retreat),
    0.2             => action(Patrol),
});
let (weight, idle) = per_child!(|bb: &Guard| {
    3.0                              => action(LookAround),
    if bb.bored { 2.0 } else { 0.5 } => action(Whistle),
    1.0                              => action(Stretch),
});
select((
    select(order_by(by_score(score).inertia(0.1), combat)),
    select(order_by(weighted(rng, weight), idle)),
))
```

Adding or reordering an arm cannot shift a value onto another child. Inside a
larger expression, such as a `scope!` body, a block holds the `let`.

## Share local values

Locals initialize once per invocation and survive suspension
and revalidation. Nodes receive references to explicitly named fields.

```rust,ignore
use flatbt::prelude::*;

let tree = scope! {
    let walk_pos: Vector2 = |bb: &mut Blackboard| bb.observed.next_patrol;
    let door_pos: Vector2 = get_visible_door_pos;
    sequence {
        ConsiderView.with(door_pos);
        wait_frames(1);
        action(PlanRoute).with(walk_pos);
    }
};
```

Initializers are `Fn(&mut Blackboard) -> T`, with the argument annotated. `ConsiderView`
receives `&Vector2`; `PlanRoute`
implements `BtAction<Blackboard, (), &Vector2>`. These nodes record considered views
and planned routes; they do not turn or move a gameplay object. Use `select { ... }`
for fallback. Nested controls share locals; nested scopes own separate locals.

A scope can be given parameters like any node, and its initializers can read
them: an initializer `Fn(&mut Blackboard, Params) -> T` receives a reborrow of what
the scope was given. Values from outside become locals on entry:

```rust,ignore
scope! {
    let to: Vector2 = |_: &mut Blackboard, target: &Vector2| *target;
    sequence { action(PlanRoute).with(to); }
}
.with(target) // in an enclosing scope; or a goal, through `with_goal`
```

For a suspending producer, declare `let cover: Vector2;` and bind
`ChooseCover.with(enemy, out cover);`. It receives `(&Enemy, &mut Option<Vector2>)`.
Missing inputs log a diagnostic and fail the consumer. Shared-local writes survive
candidate failure.

For a long node, write the binding first: `with(enemy, out cover) ChooseCover;`
binds everything after it up to `;`, so the bound locals are visible at the top.
Keep `.with(..)` for short nodes. `with` at the start of a node is reserved.

Function API: `scope`, `bind`, `read`, `write`, `params`, and `WithParams`.
See the [macro example](examples/scoped_params.rs) and
[function example](examples/scoped_params_manual.rs).

## Actions and cancellation

`action(value)` adapts `BtAction` to `BtNode`:

```text
start → None         → Failure
start → Some(state)  → is_in_progress
    true             → tick → Running(act)
    false            → complete → Success/Failure
```

Later updates query progress without restarting. State needs `Send + 'static`,
but not `Default`. `tick` both advances internal work and proposes an act — required
rather than defaulted, because an action is what occupies the agent and being
busy without saying with what is what this design removes. For a tree that
does internal planning without a gameplay act, use `Act = ()` and return unit
after updating reasoning. All callbacks run
inline while branches are considered. Blackboard writes remain even when a branch is
rejected; apply gameplay changes through the driver's final act.

For offloaded planning, `start` submits a computation, `is_in_progress` observes
it, and `complete` handles its answer. The worker advances independently;
update the BT on completion or periodically with Evaluate for reactivity.

State owns cancellation. Use `CancelOnDrop::new(handle, cancel_fn)` or implement
`BtCancel` and use `CancelOnDrop::from(handle)`. Disarm in `complete` after handling
the outcome. Drop has no blackboard argument; the handle must own cancellation access.
See the [external action example](examples/external_action.rs).

When the external work answers with a future, `await_future` is that action
already written. It starts the work from a scope input, keeps the future in its
state (leaving the branch drops it, which cancels the work), reports a waiting
act until the future answers, and writes the answer to a scope output:

```rust,ignore
let tree = scope! {
    let target: Cell = pick_target;
    let path: Path;
    sequence {
        await_future(|bb: &mut Blackboard, target: &Cell| Some(bb.paths.plan(*target)), |_| Act::Thinking)
            .with(target, out path);
        action(Walk).with(path);
    }
};
```

The future is any `Future<Output = Option<T>> + Unpin`; `None` fails the node. It
is polled once per update with a no-op waker, so keep updating the tree while it
waits. An answer ready at once is taken in the update that asked. No runtime,
allocation or `std` is involved.

## Decorators and helpers

Ready-made nodes in `flatbt::nodes`, with the `extras` feature.

| Node | Behavior |
| --- | --- |
| `repeat_while(cond, child)` | Keep `child` running, restarting it, while `cond` holds; succeed once it does not. Fail if `child` fails, or completes without running, while `cond` still holds. |
| `map_act(f, child)` | Run a subtree deciding `B` in a tree deciding `A`; its act passes through `f`. |
| `action_while(cond, act)` | Report `act(bb)` while `cond` holds, then succeed. |
| `leaf_with(f)`, `check_with(f)` | `leaf` and `check` whose callable also receives the node's parameters. |
| `invert(child)`, `force_success(child)`, `force_failure(child)` | Map the child's Success/Failure; `Running` passes through. |
| `repeat(n, child)`, `retry(n, child)` | Run `child` until it has succeeded `n` times, or until it succeeds within `n` attempts. |
| `if_else(cond, then, otherwise)` | Run one branch by `cond`, without fallback; `Evaluate` may switch it. |
| `reevaluate_when(cond, child)` | Pass `Resume` down as `Evaluate` on updates where `cond` holds. |
| `focus(lens, child)` | Run a subtree over the part of the blackboard `lens` selects. |

`repeat_while` is a goal, `guard` a requirement: a false `cond` succeeds one
and fails the other. Both ask `cond` on every update, `Resume` included, and
drop a running child when they stop, which cancels it. So
`seq((repeat_while(far, approach), interact))` approaches only while needed and
succeeds at once for an agent already close.

A condition or act is `Fn(&Blackboard)`, or `Fn(&Blackboard, Params)` to also read the node's
parameters -- for `guard`, `repeat_while` and `action_while` alike. The same
constructor takes either; annotate the closure's arguments.

```rust,ignore
let tree = scope! {
    let target: Entity = pick_target;
    sequence {
        with(target) guard(|bb: &Blackboard, target: &Entity| bb.is_alive(*target), seq((
            repeat_while(|bb: &Blackboard, target: &Entity| bb.far_from(*target), action(Approach)),
            action(Attack),
        )));
    }
};
```

The target is picked once per invocation and every node below the guard
receives it: `Approach` and `Attack` implement `BtAction<Blackboard, Act, &Entity>`.
A child that takes no parameters needs `no_params(..)`.

### Time

Time is the game's: seconds, turns or simulation ticks. The blackboard implements
`BtClock`, and spans are in its `Duration`.

```rust
use flatbt::prelude::*;

struct Game { turn: u32 }
impl BtClock for Game {
    type Instant = u32;  // `Instant + Duration` is the instant a span later
    type Duration = u32;
    fn now(&self) -> u32 { self.turn }
}
```

| Node | Behavior |
| --- | --- |
| `action_wait(span, act)` | Report `act` until `span` has passed since the node started, then succeed. |
| `timeout(span, child)` | Fail once `span` has passed since the node started, dropping (cancelling) a running child. |
| `cooldown(span, child)` | Fail without starting `child` until `span` has passed since it last started. |
| `success_cooldown(span, child)` | The same, counted from the child's last success: failed tries can be retried at once. |
| `reevaluate_every(span, child)` | Pass `Resume` down as `Evaluate` once per `span`. |

A cooldown keeps its time in node memory: per node and per agent, kept while
its branch is not running, and shown by `describe().with_inactive()`. In Bevy,
copy `Time::elapsed()` into the blackboard in the gather system, and use
`Duration` for both types.

## Goals

`goals` keeps a stack of goals and runs one subtree per kind of goal for the
goal on top. A goal asks for what it needs first with `need`: the subgoal goes on top, and
when it ends, the goal runs again from its start and `need` returns how it
went.
A blocker is just a goal: `select` and `seq` decide what to do about it.

```rust,ignore
let tree = goals::<8, _, _>(
    |w: &Blackboard| Goal::Reach(w.target),
    goal_match!(|goal: &Goal| {
        Goal::Reach(_) => select((
            seq((need(|w: &Blackboard, g: &Goal| w.door_on_the_way(g).then_some(Goal::OpenDoor)), walk)),
            seq((need(|w: &Blackboard, g: &Goal| w.door_on_the_way(g).then_some(Goal::Climb)), walk)),
        )),
        Goal::OpenDoor => seq((need(|w: &Blackboard, _: &Goal| (!w.has_key).then_some(Goal::GetKey)), open)),
        Goal::GetKey => seq((need(|w: &Blackboard, _: &Goal| Some(Goal::Reach(w.key_at))), pick_up)),
        Goal::Climb => climb,
    }),
)
.done(|w: &Blackboard, goal: &Goal| w.achieved(goal));
```

- Only the top goal runs. Pushing and popping happen in the same update, so the
  update returns the act of whichever goal ends up working.
- `need(f)`: `None` succeeds. A new subgoal is requested, and the goal's run
  stops there with `Running`, a placeholder act (`Act: Default`) that never
  leaves the stack. When the goal runs again, `need` returns the subgoal's
  result.
- Subtrees do not see the stack: `goals` pushes a requested subgoal, or
  refuses it as failed when it is already on the stack (a cycle) or the stack
  is full. A subtree can read how its subgoals ended with `GoalCall::result`.
- A goal asks for each subgoal at most once while it is on the stack, so a
  failed way falls through to the next.
- `.done(..)` is asked for every goal on the stack each update: one achieved by
  other means is popped with the goals above it. A changed root goal starts
  over.
- Run state: `DEPTH` goals and one run state of the goal subtree, for the top
  goal. No heap. Preemption drops the stack.
- Subtrees receive the goal as a parameter: `with_goal(node)` gives a node
  `&Goal`, `no_params(node)` adapts a node taking `()`.

## Bevy

Add the `flatbt-bevy` crate. A tree thinks with an agent's mutable blackboard component and returns its final act.
The tick publishes that act component, and ordinary systems carry it out.
Considered alternatives keep their blackboard and node-memory writes.

Choose the `flatbt-bevy` release line matching the application's Bevy version:

| Bevy | `flatbt-bevy` |
| --- | --- |
| 0.19 | 0.1.x |
| 0.20 | 0.2.x |

Both lines use the same API and imports, with no version-selection features.
Packages are still unpublished; the local checkout below targets Bevy 0.20.

```toml
flatbt-bevy = { path = "../FlatBT/crates/flatbt-bevy" }
```

```rust,ignore
use bevy::prelude::*;
use flatbt_bevy::prelude::*; // FlatBT's prelude plus the Bevy types

/// What the agent perceives, plus mutable working memory.
#[derive(Component, Default)]
struct Guard { observed: Observed, reload_options_considered: u32 }

#[derive(Default)]
struct Observed { ammo: u32, alarm: bool, reload_left: u32, intruder: f32 }

/// What it decides. An order to the world, not a change to it.
#[derive(Component, Clone, Copy, PartialEq)]
enum Act { MarchingTo(f32), Firing, Reloading }

fn guard_tree() -> impl BehaviorNode<Guard, Act> {
    select((
        guard(alarm_raised, action(FireAt)),
        seq((check(|g: &Guard| g.observed.ammo == 0), action(Reload))),
        action(MarchTo { where_to: |g: &Guard| g.observed.intruder }),
    ))
}

app.add_plugins(BehaviorPlugin::for_tree(guard_tree))
    .add_systems(Update, gather.before(BehaviorSystems))
    .add_systems(Update, (march, shoot, refill).after(BehaviorSystems));

commands.spawn((Ammo(2), Guard::default(), Behavior::for_tree(guard_tree)));
```

One system then carries the act out, and never mentions the tree, the
blackboard, or FlatBT. Prefer a single exhaustive `match` over a system per
variant: adding an act stops it compiling until it is handled, where a system
per variant would silently ignore it.

```rust,ignore
fn carry_out(mut guards: Query<(&Act, &mut Ammo, &mut Destination)>) {
    for (act, mut ammo, mut destination) in guards.iter_mut() {
        let mut headed_for = None;
        match act {
            // Handed to whoever owns movement -- a path request, an animation
            // state, whatever that subsystem reads.
            Act::MarchingTo(target) => headed_for = Some(*target),
            Act::Firing => ammo.0 = ammo.0.saturating_sub(1),
            Act::Reloading => ammo.0 = (ammo.0 + 3).min(6),
        }
        destination.set_if_neq(Destination(headed_for));
    }
}
```

An arm need not do the work: delegating is often the point, and the act is a
good place to decide who gets it.

| API | Behavior |
| --- | --- |
| `BehaviorPlugin::for_tree(builder)` | Builds one tree and adds its tick; `.in_schedule(..)`, `.parallel()`, `.tick_mode(..)` |
| `Behavior::for_tree(builder)` | Component holding one agent's invocation state |
| `stop_behavior(builder)`, `restart_behavior(builder)` | Stop an agent or send it back to the root, on `Commands` or `EntityWorldMut` |
| `Behavior::tick` | The tick itself, for a game that registers its own system |
| `BehaviorNode<Blackboard, Act>` | What a tree over a blackboard deciding `Act` is; also names a subtree |
| `Tick` | What a tick does with one agent: `Evaluate`, `Resume` or `Skip` |
| `evaluate_every`, `act_every` | Periodic revalidation, staggered across agents |
| `BehaviorSystems` | Set containing every tick, for ordering game systems |

### Contracts

- **The act is the interface.** An agent doing something carries its act
  component; one whose tree ended carries none. `Query<&Act>` is exactly the
  agents with a standing order, and `Without<Act>` the idle ones. A changed act
  is written in place with `set_if_neq`; only appearing and disappearing cost an
  insert or a remove, applied right after the tick. A warmed tick whose acts only
  change value allocates nothing and adds no sync point.
- **Nodes reason from observations.** An action proposes an act, the tick
  publishes the final one, and gameplay systems carry it out. Fresh observations
  report the outcome to `is_in_progress`. Planning may update reasoning while
  observed ammunition and position stay as gathered. Systems issuing gameplay
  `Commands` do so when carrying out the final act.
- **Stopping releases the act.** Removing the `Behavior`, by despawn or by
  swapping trees included, takes the act back in a removal hook:

  ```rust,ignore
  commands.entity(guard).stop_behavior(guard_tree);   // the act goes with it
  commands.entity(guard).restart_behavior(guard_tree); // still an agent, back at the root
  ```

  Removing the blackboard component does not stop an agent: nothing ticks it, and it keeps
  its last act.
- **The blackboard holds perception and working memory.** The game refreshes sensory
  fields before `BehaviorSystems`, at its own rates, while preserving thoughts
  the tree should remember. Node writes remain after rejected branches and
  bypass change detection, so `Changed<Guard>` never sees them. Systems carrying
  out the final act update gameplay state.
- **The builder names the tree.** It is called once, at registration, into a
  resource; `Behavior::for_tree` only takes its type, so a closure's captures
  configure nothing at the agent. Vary a tree with a second builder function.
  Spell it the same at both sites: `shoot` and `shoot as fn() -> _` name
  different trees. A `Behavior`'s type cannot be written out, which is why
  `stop_behavior` and `restart_behavior` take the builder.
- **An agent costs its suspended state**, sized for its tree, with no allocation.
  An agent whose tree was never registered is ticked by nothing.

The reasoning behind each is in the crate docs: `cargo doc -p flatbt-bevy --open`.

### Ticking

A failed `Resume` in `Behavior::tick` is followed by a fresh `Evaluate` in the
same tick. The second pass sees the first pass's blackboard and memory writes; only
the final act is published. A tick can therefore contain two tree passes.

`BehaviorPlugin::for_tree(builder)` builds the tree and adds its tick when the
app is built, so the tick is in place before any agent exists and any schedule
will do: `First` through `Last`, `FixedUpdate`, or one the game runs itself. It
also carries that tree's ordering, run conditions and `.parallel()`.

What a tick does with one agent is `tick_mode`'s answer, per agent per tick. It
receives the blackboard and a `TickAt`: the agent's `Entity` and the schedule's
`Time` (zero without one).

```rust,ignore
BehaviorPlugin::for_tree(guard_tree).tick_mode(|guard: &Guard, _| {
    if guard.alarm_changed { Tick::Evaluate }
    else if guard.walking { Tick::Skip }
    else { Tick::Resume }
})
```

`Evaluate` is the default: it reconsiders choices from the root. `Resume`
follows the saved choice, and `Skip` leaves the invocation untouched. Choose
the cadence the agent needs: different modes can visit different alternatives
and retain different thoughts.

`Skip` does not enter the tree at all and leaves both the suspended invocation
and the standing act alone, so the systems carrying that act out keep seeing it.
It is the one thing no node inside the tree can do: a node can continue an
invocation or end it, but not leave it untouched.

For a tree that should rethink periodically, `evaluate_every` answers on a period
without putting the whole population on one frame; each agent's slot comes from
its `Entity`, so nothing is stored. `act_every` is the same with `Skip` between
slots, for a tree whose every action is carried out by systems.

```rust,ignore
BehaviorPlugin::for_tree(guard_tree)
    .tick_mode(|_, at| evaluate_every(Duration::from_millis(250), at))
```

A Bevy task is a future: `await_future` can wait on work spawned on
`AsyncComputeTaskPool` (a `Task<Option<T>>`), and dropping the task when the
branch is left cancels it. The task is polled only when the agent is ticked, so
tick a waiting agent (`Resume` or `Evaluate`, not `Skip`) to see its answer.

### Turn based, and stopping

Nothing here assumes a frame loop. Register the tick in whatever schedule the
turn runs in with `in_schedule`, and gate whose turn it is with `Tick::Skip`:

```rust,ignore
BehaviorPlugin::for_tree(fighter)
    .in_schedule(TurnPhase)
    .tick_mode(|agent: &Agent, _| if agent.has_turn { Tick::Resume } else { Tick::Skip })
```

A turn spanning several ticks needs no extra state: the invocation waits exactly
where it was, and so does the act. Stopping every tree at once is a run
condition on the set, which freezes both the same way:

```rust,ignore
app.configure_sets(Update, BehaviorSystems.run_if(not(paused)));
```

`.parallel()` spreads agents across the task pool and accepts the same trees. It
needs `bevy_ecs`'s `multi_threaded` feature, which the full `bevy` crate
enables. Two *different* trees overlap only if their blackboards and acts
differ, since Bevy schedules on declared component access rather than on which
entities match.

### Authoring

Trees use FlatBT's own API over a plain blackboard and act type: `seq`,
`select`, `check`, `leaf`, `choose!`, `scope!`, `action` and custom `BtNode`s. A
subtree is a function returning `impl BehaviorNode<Guard, Act>`; a custom node
implements `BtNode<Guard, Act>`. Tree state and memory must be `Sync`, as Bevy requires of
every component.

```sh
cargo run -p flatbt-bevy --example guards
```

## Debugging

`state.describe()` writes the running path: `{}` on one line for logs, `{:#}`
one node per line. Scope locals and policy progress appear as fields, such as
`repeat {times: 3, done: 1}` or
`select {order: by_score, position: 1, tried: {0}}`.

```rust
use flatbt::prelude::*;

#[derive(Debug, PartialEq)]
enum Act {
    Fire(u32),
    Reload,
}

fn has_ammo(ammo: &u32) -> bool {
    *ammo > 0
}

let tree = select((
    named("attack", scope! {
        let burst: u32 = |ammo: &mut u32| (*ammo).min(3);
        sequence {
            check(has_ammo);
            leaf_with(|_: &mut u32, burst: &u32| NodeResult::Running(Act::Fire(*burst)))
                .with(burst);
        }
    }),
    named("reload", leaf(|_: &mut u32| NodeResult::Running(Act::Reload))),
));
let mut state = BtState::new(&tree);
let doing = update(&tree, &mut state, &mut 5, EntryMode::Evaluate).act();
assert_eq!(doing, Some(Act::Fire(3)));
assert_eq!(
    state.describe().to_string(),
    "select > attack (scope) {burst: 3} > seq > leaf_with",
);
```

Each node shows as `name (kind)`, or its kind alone. Names come from
`named("..", node)` or `node.named("..")`, or from code: a function item passed
to `leaf`, `check` or `guard`, an action or custom node type, a `scope!` local. `choose!` and
`per_child!` prefix each arm with its pattern: `0 => reload (leaf)`. Locals
whose type is not `Debug` show as `..`.

`.with_inactive()` adds the nodes off the path to `{:#}`, marked `-`. For
another format, implement `inspect::Inspector` and pass it to
`state.inspect(..)`. A driver using `update_slot` calls
`inspect::describe(&tree, slot.as_ref(), &memory)`; a Bevy agent,
`behavior.describe(tree.get())`.

`state.path_id()` fingerprints the running path, ignoring field values: log
`describe()` only when it differs from the last tick's, and a log holds one
line per decision.

Custom nodes show under their type name; a composing node overrides
`BtNode::inspect` to report its children. An action reports its own fields by
overriding `BtAction::inspect`:

```rust,ignore
fn inspect(&self, state: Option<&Self::State>, inspector: &mut dyn Inspector) {
    if let Some(walk) = state {
        inspector.field("to", &walk.target); // Walk (action) {to: 5}
    }
}
```

In Bevy, add `DebugBehavior` to an agent. The plugin keeps its path text
current after each tick and marks it changed only when the path changes, so
`Query<&DebugBehavior, Changed<DebugBehavior>>` logs decisions, not frames.

### Why a branch was chosen

A trace shows every node the last update entered, including branches that
were tried and dropped, and a tree that failed outright:

```rust,ignore
let log = TraceLog::new(); // one per traced agent, kept by the caller
let _ = update(&tree, &mut state, &mut 0, log.entry(EntryMode::Evaluate));
println!("{:#}", state.trace(&log));
```

```text
select {next: [RunChild(0), RunChild(1)]} → Running
  attack (seq) {next: [RunChild(0), Failure]} → Failure
    has_ammo (guard) {if: false} → Failure    ← cause
  reload (leaf) → Running
```

A saved invocation shows `(resume)` or `(evaluate)`; fresh ones are unmarked.
`← cause` marks a node that failed while none of the children it entered
did. Braces hold what each node decided: a control's answers (`next`), a
condition (`if`, `while`), an order's `score`, `weight` and `pick`, an
action's `started` and `completed`, a diagnostic's `error`. A node called
several times shows each call's values after its outcome. `{}` writes the
nodes still running on one line.

A custom node records its own values the same way, and they appear with no
other code:

```rust,ignore
entry.record("target", || target); // runs only while traced
```

Drivers take `log.entry(mode)` wherever they take a mode; the log reaches every
node through its `Entry`. Each update clears the log and reuses its buffer. A
driver using `update_slot` formats with `trace::trace(&tree, slot.as_ref(),
&memory, &log)`. Traces record only in debug builds with `std`
(`flatbt::trace::ENABLED`): elsewhere `log.entry(mode)` is the mode alone and
release code is unchanged.

## Custom nodes

Implement `BtNode<Blackboard, Act = (), Params = ()>`. Keep configuration in the
definition and mutable invocation data in `State: Default + Send + 'static`.
`Act` is what the node reports the agent is doing while it runs; a node that
never runs stays generic over it and never names it.
`Params` carries parameters separately from blackboard; the root supplies `()`.
Scopes bind references to local fields. `no_params(node)` adapts unit-parameter nodes.

`update` receives an `Entry`: `entry.mode()` is Resume or Evaluate. A composing
node owns its children's state, initialization, fresh-entry Evaluate, and
cleanup on completion or replacement. Any node may suspend without implementing
`BtAction`; see [WaitFrames](examples/support/wait_frames.rs).

- Blackboard and node-memory writes remain after failed or replaced branches and can
  inform later choices. Only the root's final act is applied to the world by the
  driver; action callbacks run while alternatives are considered.
- `NodeResult::error` and `ControlOp::error` report a diagnostic and return Failure.
  Diagnostics go to stderr; `set_error_handler` sends them elsewhere. Without
  the `std` feature they are discarded.
  Ordinary Failure is silent.
- User panics propagate. Reset state before reuse after an unwind.
- Custom policies must terminate; there is no execution budget.
- Controls store one active child in an enum. Large states and nested candidates
  can require substantial stack space. State may move when a candidate is selected.

### Showing up in `describe()` and traces

Most nodes need nothing: the parent that calls a node records the call, and a
node without children shows under its type name. Only a node that calls
children itself has work to do.

| New node | Implement | For free | Optional |
| --- | --- | --- | --- |
| Control | `BtControl`, built with `control(policy, children)` | Children traced and reported; ids counted; each answer recorded | `kind()` for its name, `inspect()` for fields |
| Action | `BtAction`, wrapped with `action(..)` | `Walk (action)`, each call traced, `started` / `completed` | `BtAction::inspect` for fields |
| Order | `BtOrder`, used with `order_by(order, children)` | Each `pick` | `entry.record` in `next` for what a pass is ordered by |
| Leaf, condition, any node without children | `BtNode` | Type name, each call traced | `BtNode::inspect` for a kind, name or fields; `entry.record` for values |
| Node that calls its own children | `BtNode` | Runs; traced as one line | `NODES`, `entry.run`, `inspect`, below |

A control is only a policy: `ControlNode` runs its children through the entry
and reports them, so a new selection rule is traced with nothing else written.

```rust,ignore
/// Tries children in order, giving up after `tries` failures.
struct FirstOf {
    tries: u32,
}

impl<C> BtControl<C> for FirstOf {
    type State = u32; // failures so far
    type Memory = ();
    // begin, child_succeeded, child_failed ...

    fn kind(&self) -> &'static str {
        "first_of"
    }

    fn inspect(&self, failed: Option<&u32>, _: &(), _: Option<usize>, inspector: &mut dyn Inspector) {
        inspector.field("tries", &self.tries);
        if let Some(failed) = failed {
            inspector.field("failed", failed);
        }
    }
}

let tree = control(FirstOf { tries: 2 }, (check(big), Doubled(check(big)), wait));
```

A node that calls its own children declares its subtree size, runs each child
through its entry, and reports each child in `inspect`, with the state it holds
for it:

```rust,ignore
/// Runs its child with the blackboard doubled.
struct Doubled<N>(N);

impl<A, N: BtNode<u32, A>> BtNode<u32, A> for Doubled<N> {
    type State = N::State;
    type Memory = N::Memory; // this node keeps none; the child's is passed on
    const NODES: usize = 1 + N::NODES; // this node and its subtree

    fn update(
        &self,
        state: &mut N::State,
        memory: &mut N::Memory,
        bb: &mut u32,
        _: (),
        entry: Entry<'_>,
    ) -> NodeResult<A> {
        *bb *= 2;
        // Offset 1: the first child. `run_candidate` for a fresh invocation.
        let result = entry.run(1, &self.0, state, memory, bb, ());
        *bb /= 2;
        result
    }

    fn inspect(&self, state: Option<&N::State>, memory: &N::Memory, inspector: &mut dyn Inspector) {
        inspector.node(NodeInfo::new("doubled", state.is_some()), |inspector| {
            self.0.inspect(state, memory, inspector)
        });
    }
}
```

```text
first_of {tries: 2} → Failure
  big (check) → Failure    ← cause
  doubled → Failure
    big (check) → Failure    ← cause
```

A second child's offset is `1 + A::NODES`, a third's adds `B::NODES`, and
`NODES` sums them all plus one. Without any of this the node still runs, and is
traced as one line with its outcome; nothing below it is recorded, rather than
numbered from the wrong node. If `NODES` and `inspect` disagree, the trace says
so.

## Examples

Run any example:

```sh
cargo run --example resume
```

| Example | Shows |
| --- | --- |
| [thinking](examples/thinking.rs) | Observe ammunition, reject a shot, apply the final act, observe the outcome |
| [acts](examples/acts.rs) | What a tree decides, as an enum the driver matches |
| [acts_dyn](examples/acts_dyn.rs) | The same, with the act as a trait object |
| [synchronous](examples/synchronous.rs) | Internal reasoning with composition and a custom policy |
| [resume](examples/resume.rs) | Wait across updates, then continue |
| [revalidation](examples/revalidation.rs) | Preserve or preempt a saved branch |
| [choose](examples/choose.rs) | Blackboard-driven and nested choice |
| [action](examples/action.rs) | Inline lifecycle for planning work |
| [external_action](examples/external_action.rs) | External planning, 10 worker frames / 3 BT updates |
| [scoped_params](examples/scoped_params.rs) | Named local bindings |
| [scoped_params_manual](examples/scoped_params_manual.rs) | Equivalent function API |

## Advanced configuration

<details>
<summary>Features, tuple limits, and Bevy requirements</summary>

### Features

Both on by default.

| Feature | Adds |
| --- | --- |
| `extras` | `flatbt::nodes` (`BtAction`, `action`, `await_future`, cancellation, `choose!`, `order_by` and `per_child!`, decorators and helpers) and `flatbt::scope` (`scope!`, bindings) |
| `std` | Diagnostics on stderr, and `set_error_handler` to route them elsewhere |

Without `std` the crate is `no_std`; diagnostics are discarded, and the node
still fails. For the runtime and composition only:

```toml
flatbt = { path = "../FlatBT", default-features = false }
# embedded, with the extras: features = ["extras"]
```

`flatbt-bevy` is a separate crate so that a Bevy upgrade never forces a
breaking release of `flatbt`. Both supported Bevy release lines require Rust 1.95.

### Tuple limits

Default: 32 children and 32 parameters. Configure in the consuming workspace's
`.cargo/config.toml`:

```toml
[env]
FLATBT_MAX_CHILDREN = "64"
FLATBT_MAX_PARAMS = "64"
```

Limits are non-negative build settings shared by all trees. Zero generates only
empty tuples. Changes regenerate on the next build. Existing environment variables
win; use `{ value = "64", force = true }` to override them.

Larger limits increase generated code and may require a higher macro recursion
limit. Tuples above the limit fail to compile. Custom `ParamShape` structs have
no generated tuple limit.

</details>

## API reference

From the checkout, run `cargo doc -p flatbt --open`.

[Contributing](CONTRIBUTING.md)

## License

Licensed under either of

- [Apache License, Version 2.0](LICENSE-APACHE)
- [MIT license](LICENSE-MIT)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in this project by you, as defined in the Apache-2.0 license,
shall be dual licensed as above, without any additional terms or conditions.
