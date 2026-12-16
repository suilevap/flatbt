//! Saving one agent's invocation and memory, and putting it back.
//!
//! A snapshot is the state itself, not a description of it: the active child
//! of every control on the running path, sequence cursors, the instants time
//! nodes started at, repeat counters, scope locals, goal stacks, and every
//! node's memory, cooldowns included. Restoring one continues the stage an
//! agent was in. Rebuilding the same blackboard and ticking a fresh tree
//! doesn't, because a sequence's stage lives only in its cursor and a fresh
//! tree replays the leaves before it.
//!
//! The `serde` feature derives serialization for every state type the
//! library owns, so a tree snapshots when the state the application owns
//! does: action state, scope locals, goals, custom node state, and the
//! clock's instant. A tree holding something that can't be written down —
//! a cancellation handle, an ECS entity it hasn't keyed — simply doesn't
//! get the methods, at compile time rather than at save time.
//!
//! Instants travel verbatim. A timeout restored against the same clock
//! keeps its deadline; a caller whose clock restarts between save and load
//! owns that difference, exactly as it would for any other saved instant.

use core::fmt;

use crate::BtNode;

use crate::inspect::{Inspector, NodeInfo};
/// Serde itself, so `scope!` can derive on locals it declares in a
/// caller's crate without that crate depending on serde directly.
#[doc(hidden)]
pub use serde;

/// The snapshot shape this version writes. A different number is refused.
pub const SNAPSHOT_VERSION: u32 = 1;

/// One agent's invocation and memory, bound to the tree that produced them.
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Snapshot<State, Memory> {
    version: u32,
    /// Structure of the tree: every node's kind, name, label and reported
    /// configuration, in the order `inspect` walks them.
    fingerprint: u64,
    nodes: usize,
    state: Option<State>,
    memory: Memory,
}

impl<State, Memory> Snapshot<State, Memory> {
    pub(crate) fn new<Context, Act, Node>(tree: &Node, state: Option<State>, memory: Memory) -> Self
    where
        Node: BtNode<Context, Act>,
    {
        Self {
            version: SNAPSHOT_VERSION,
            fingerprint: fingerprint(tree),
            nodes: Node::NODES,
            state,
            memory,
        }
    }

    /// Checks this snapshot belongs to `tree`, then hands back its parts.
    /// Nothing is applied on a refusal, so a caller can keep the agent it
    /// already had.
    pub(crate) fn into_parts<Context, Act, Node>(
        self,
        tree: &Node,
    ) -> Result<(Option<State>, Memory), SnapshotError>
    where
        Node: BtNode<Context, Act>,
    {
        if self.version != SNAPSHOT_VERSION {
            return Err(SnapshotError::Version {
                saved: self.version,
                current: SNAPSHOT_VERSION,
            });
        }
        let current = fingerprint(tree);
        if self.fingerprint != current || self.nodes != Node::NODES {
            return Err(SnapshotError::DifferentTree {
                saved_nodes: self.nodes,
                current_nodes: Node::NODES,
            });
        }
        Ok((self.state, self.memory))
    }

    /// Whether an invocation was running when this was taken.
    pub fn is_running(&self) -> bool {
        self.state.is_some()
    }
}

/// Why a snapshot wasn't applied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotError {
    /// Written by a different snapshot shape.
    Version { saved: u32, current: u32 },
    /// The tree changed since the save, or this is another tree. Node
    /// counts match when only the structure within them moved.
    DifferentTree {
        saved_nodes: usize,
        current_nodes: usize,
    },
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Version { saved, current } => {
                write!(f, "snapshot version {saved}, this build reads {current}")
            }
            Self::DifferentTree {
                saved_nodes,
                current_nodes,
            } => write!(
                f,
                "snapshot is for a different tree ({saved_nodes} nodes saved, {current_nodes} now)"
            ),
        }
    }
}

#[cfg(feature = "std")]
impl std::error::Error for SnapshotError {}

/// Hashes the tree as `inspect` reports it with no invocation and default
/// memory, so configuration counts and live state doesn't. Names taken from
/// code are included: renaming a leaf function changes the tree as far as a
/// save is concerned, which is the safe direction.
fn fingerprint<Context, Act, Node: BtNode<Context, Act>>(tree: &Node) -> u64 {
    struct Hash(u64);
    impl Hash {
        fn write(&mut self, bytes: &[u8]) {
            // FNV-1a. This distinguishes trees a developer edited; it isn't
            // defending anything.
            for byte in bytes.iter().chain(core::iter::once(&0xff)) {
                self.0 ^= u64::from(*byte);
                self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
            }
        }
    }
    impl Inspector for Hash {
        fn enter(&mut self, node: NodeInfo<'_>) -> bool {
            self.write(b"(");
            self.write(node.kind().as_bytes());
            self.write(node.name().unwrap_or("").as_bytes());
            self.write(node.label().unwrap_or("").as_bytes());
            true
        }

        fn field(&mut self, name: &str, value: &dyn fmt::Debug) {
            self.write(name.as_bytes());
            // Configuration only: state is None and memory is default, so a
            // reported clock or counter reads as its starting value.
            #[cfg(feature = "std")]
            self.write(std::format!("{value:?}").as_bytes());
            #[cfg(not(feature = "std"))]
            let _ = value;
        }

        fn exit(&mut self) {
            self.write(b")");
        }
    }
    let mut hash = Hash(0xcbf2_9ce4_8422_2325);
    tree.inspect(None, &Node::Memory::default(), &mut hash);
    hash.0
}

/// Fixed arrays of any length, which serde only covers up to 32. Used by
/// the goal stack, whose depth the caller picks.
pub(crate) mod array {
    use core::marker::PhantomData;

    use serde::de::{self, SeqAccess, Visitor};
    use serde::ser::SerializeSeq;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<T: Serialize, const N: usize, S: Serializer>(
        value: &[T; N],
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(N))?;
        for item in value {
            seq.serialize_element(item)?;
        }
        seq.end()
    }

    pub fn deserialize<'de, T: Deserialize<'de>, const N: usize, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<[T; N], D::Error> {
        struct Visit<T, const N: usize>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>, const N: usize> Visitor<'de> for Visit<T, N> {
            type Value = [T; N];
            fn expecting(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
                write!(f, "an array of {N}")
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<[T; N], A::Error> {
                let mut items = alloc::vec::Vec::with_capacity(N);
                while let Some(item) = seq.next_element()? {
                    items.push(item);
                }
                items
                    .try_into()
                    .map_err(|_| de::Error::invalid_length(N, &"a different number of elements"))
            }
        }
        deserializer.deserialize_seq(Visit::<T, N>(PhantomData))
    }
}
