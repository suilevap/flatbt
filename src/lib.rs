//! Resumable behavior trees with static dispatch and inline state.
//!
//! An update says whether the invocation ended, and if it did not, what the
//! agent is now doing. `BtState<_, _>` below says this tree decides nothing, so
//! its act type is `()`:
//!
//! ```
//! use flatbt::prelude::*;
//!
//! let tree = seq((
//!     check(|ammo: &usize| *ammo > 0),
//!     leaf(|ammo: &mut usize| {
//!         *ammo -= 1;
//!         NodeResult::Success
//!     }),
//! ));
//! let mut state: BtState<_, _> = BtState::new(&tree);
//! let mut ammo = 1;
//! assert_eq!(update(&tree, &mut state, &mut ammo, EntryMode::Resume), NodeResult::Success);
//! assert_eq!(ammo, 0);
//! ```
//!
//! A tree that decides something names the act type in the nodes that decide,
//! and it unifies from there without being written out:
//!
//! ```
//! use flatbt::prelude::*;
//!
//! #[derive(Debug, PartialEq)]
//! enum Act {
//!     Reloading,
//! }
//!
//! let tree = seq((
//!     check(|ammo: &usize| *ammo == 0),
//!     leaf(|_: &mut usize| NodeResult::Running(Act::Reloading)),
//! ));
//! let mut state = BtState::new(&tree);
//! let mut ammo = 0;
//! let doing = update(&tree, &mut state, &mut ammo, EntryMode::Evaluate).act();
//! assert_eq!(doing, Some(Act::Reloading));
//! ```
//!
//! The crate root holds the runtime and basic composition. `nodes` adds
//! actions and `choose!`; `scope` adds invocation-local values and `scope!`.
//! [`prelude`] imports all of it.
//!
//! Features, both on by default:
//!
//! - `extras`: the `nodes` and `scope` modules. Without it, the crate is the
//!   runtime and composition only.
//! - `std`: diagnostics on stderr and `set_error_handler`. Without it the crate
//!   is `no_std` and allocation-free, and diagnostics are discarded.
//! - `serde` (off by default): [`snapshot`], saving one agent's invocation
//!   and memory and putting it back. It brings serde, so it isn't folded
//!   into either feature above.

#![no_std]
#![forbid(unsafe_code)]

#[cfg(feature = "std")]
extern crate std;

#[cfg(feature = "serde")]
extern crate alloc;

pub mod composition;
pub mod inspect;
#[cfg(feature = "extras")]
pub mod nodes;
pub mod params;
pub mod prelude;
pub mod runtime;
#[cfg(feature = "extras")]
pub mod scope;
#[cfg(feature = "serde")]
pub mod snapshot;
pub mod trace;

pub use composition::{
    BtChildren, BtControl, Check, ControlMemory, ControlNode, ControlOp, ControlState, Guarded,
    Leaf, ReadFn, ReadsContext, ReadsParams, Selector, Sequence, check, child_state, control,
    guard, leaf, select, seq,
};
#[cfg(feature = "extras")]
pub use nodes::{
    ActionNode, ActionWait, ActionWhile, AwaitFuture, Awaiting, BtAction, BtCancel, BtClock,
    BtOrder, ByScore, CancelOnDrop, CheckWith, Choose, ChooseNode, Cooldown, Focus, GoalCall,
    Goals, IfElse, LeafWith, MapAct, Need, Ordered, ReevaluateEvery, ReevaluateWhen, Remap, Repeat,
    RepeatWhile, Retry, Shuffled, Timeout, Weighted, action, action_wait, action_while,
    await_future, by_score, check_with, cooldown, focus, force_failure, force_success, goals,
    if_else, invert, leaf_with, map_act, need, order_by, random_select, reevaluate_every,
    reevaluate_when, repeat, repeat_while, retry, shuffle_seq, shuffled, success_cooldown, timeout,
    utility, weighted, weighted_select, when_goal, with_goal,
};
pub(crate) use runtime::log_error;
pub use runtime::{BtNode, BtState, Entry, EntryMode, NodeResult, update, update_slot};
#[cfg(feature = "std")]
pub use runtime::{ErrorHandler, set_error_handler};
#[cfg(feature = "serde")]
pub use runtime::{restore_slot, snapshot_slot};
#[cfg(feature = "serde")]
pub use snapshot::{SNAPSHOT_VERSION, Snapshot, SnapshotError};

include!(concat!(env!("OUT_DIR"), "/child_indices.rs"));
