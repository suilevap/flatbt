/// Owns named locals with explicit sequence/select control flow.
///
/// - `let name: Type = callback;`: initialize with `Fn(&mut Context) -> Type`,
///   or `Fn(&mut Context, Params) -> Type` to read what the scope itself was
///   given: `scope! { .. }.with(target)` passes `&Target`.
/// - `let name: Type;`: reserve an output slot for a producer.
/// - `Node.with(name);`: shared input. `out name`: exclusive output slot.
/// - `with(name, out other) Node;`: the same binding written first, for a long
///   node. It binds everything after it up to `;`. `with` at the start of a
///   node is therefore reserved.
/// - Plain node expressions use unit parameters; constructors take ordinary Rust
///   arguments. Only `.with(...)` or a leading `with(...)` binds runtime fields.
///   Annotate the initializer's argument. Nested sequence/select blocks share
///   locals.
///
/// Definitions are built once. Initializers run in declaration order before the
/// body, once per invocation; Resume/Evaluate preserve them while Running.
/// Missing inputs fail at runtime; Rust rejects aliasing writes.
/// Parameter tuple limit: `FLATBT_MAX_PARAMS`.
///
/// ```
/// use flatbt::{BtNode, BtState, Entry, EntryMode, NodeResult, update};
/// use flatbt::scope::scope;
/// struct Observe;
/// impl BtNode<Vec<u32>, (), &u32> for Observe {
///     type State = ();
///     type Memory = ();
///     fn update(&self, _: &mut (), _: &mut (), ctx: &mut Vec<u32>, input: &u32, _: Entry<'_>) -> NodeResult {
///         ctx.push(*input);
///         NodeResult::Success
///     }
/// }
/// let tree = scope! {
///     let walk_pos: u32 = |_: &mut Vec<u32>| 10;
///     let door_pos: u32 = |_: &mut Vec<u32>| 90;
///     sequence {
///         Observe.with(door_pos);
///         Observe.with(walk_pos);
///     }
/// };
/// let mut state: BtState<_, _> = BtState::new(&tree);
/// let mut trace = Vec::new();
/// assert_eq!(update(&tree, &mut state, &mut trace, EntryMode::Resume), NodeResult::Success);
/// assert_eq!(trace, [90, 10]);
/// ```
///
/// Two exclusive parameters cannot borrow the same slot:
///
/// ```compile_fail,E0499
/// use flatbt::{BtNode, BtState, Entry, NodeResult};
/// use flatbt::scope::scope;
/// struct TwoOutputs;
/// impl BtNode<(), (), (&mut Option<u32>, &mut Option<u32>)> for TwoOutputs {
///     type State = ();
///     type Memory = ();
///     fn update(&self, _: &mut (), _: &mut (), _: &mut (), _: (&mut Option<u32>, &mut Option<u32>), _: Entry<'_>) -> NodeResult {
///         NodeResult::Success
///     }
/// }
/// let tree = scope! {
///     let value: u32;
///     sequence { TwoOutputs.with(out value, out value); }
/// };
/// let _state = BtState::new(&tree);
/// ```
#[doc(hidden)]
#[macro_export]
macro_rules! __flatbt_scope {
    (@locals [$locals:ident $value:ident] [$($fields:tt)*] [$($init:tt)*];
        let $field:ident: $ty:ty = $callback:expr; $($rest:tt)*) => {
        $crate::__flatbt_scope!(@locals [$locals $value]
            [$($fields)* $field: ::core::option::Option<$ty>,]
            [$($init)* $crate::inspect::WithName::named($crate::scope::init_local($callback,
                |$value: &mut $locals| &mut $value.$field), stringify!($field)),]; $($rest)*)
    };
    (@locals [$locals:ident $value:ident] [$($fields:tt)*] [$($init:tt)*];
        let $field:ident: $ty:ty; $($rest:tt)*) => {
        $crate::__flatbt_scope!(@locals [$locals $value]
            [$($fields)* $field: ::core::option::Option<$ty>,] [$($init)*]; $($rest)*)
    };
    (@locals [$locals:ident $value:ident] [$($field:ident: $ty:ty,)*] [$($init:tt)*];
        $control:ident { $($body:tt)* } $(;)?) => {{
        $crate::__flatbt_locals!($locals { $($field: $ty,)* });
        // Reports each local, with `Debug` when its type has it and `..` otherwise.
        fn inspect_locals(locals: &$locals, inspector: &mut dyn $crate::inspect::Inspector) {
            #[allow(unused_imports)]
            use $crate::inspect::__private::{Probe, ViaDebug as _, ViaOpaque as _};
            $($crate::inspect::__private::local(inspector, stringify!($field),
                locals.$field.as_ref().map(|value| (&Probe(value)).probe()));)*
        }
        $crate::__flatbt_scope!(@init [$($init)*] $crate::scope::scope::<$locals, _>(
            $crate::__flatbt_scope!(@children [$locals $value] $control []; $($body)*)))
            .inspect_locals(inspect_locals)
    }};
    (@init [] $scope:expr) => { $scope };
    (@init [$($init:tt)+] $scope:expr) => { $scope.init(($($init)+)) };
    (@children $setup:tt $control:ident [$($nodes:tt)*]; sequence { $($body:tt)* } $($rest:tt)*) => {
        $crate::__flatbt_scope!(@children $setup $control
            [$($nodes)* $crate::__flatbt_scope!(@children $setup sequence []; $($body)*),]; $($rest)*)
    };
    (@children $setup:tt $control:ident [$($nodes:tt)*]; select { $($body:tt)* } $($rest:tt)*) => {
        $crate::__flatbt_scope!(@children $setup $control
            [$($nodes)* $crate::__flatbt_scope!(@children $setup select []; $($body)*),]; $($rest)*)
    };
    (@children $setup:tt $control:ident $nodes:tt; ; $($rest:tt)*) => {
        $crate::__flatbt_scope!(@children $setup $control $nodes; $($rest)*)
    };
    (@children [$locals:ident $value:ident] sequence [$($nodes:tt)*];) => { $crate::seq(($($nodes)*)) };
    (@children [$locals:ident $value:ident] select [$($nodes:tt)*];) => { $crate::select(($($nodes)*)) };
    // A leading with(...) binds the whole node after it, up to its `;`.
    (@children $setup:tt $control:ident $nodes:tt; with ($($args:tt)*) ; $($rest:tt)*) => {
        compile_error!("expected a node after with(...)")
    };
    (@children $setup:tt $control:ident $nodes:tt; with ($($args:tt)*) $($rest:tt)+) => {
        $crate::__flatbt_scope!(@prefixed $setup $control $nodes [$($args)*] []; $($rest)+)
    };
    (@prefixed $setup:tt $control:ident [$($nodes:tt)*] [$($args:tt)*] [$($node:tt)+]; ; $($rest:tt)*) => {
        $crate::__flatbt_scope!(@children $setup $control
            [$($nodes)* $crate::__flatbt_scope!(@args $setup [$($node)+] []; $($args)*),]; $($rest)*)
    };
    (@prefixed $setup:tt $control:ident $nodes:tt $args:tt [$($node:tt)*]; $next:tt $($rest:tt)*) => {
        $crate::__flatbt_scope!(@prefixed $setup $control $nodes $args [$($node)* $next]; $($rest)*)
    };
    (@children $setup:tt $control:ident $nodes:tt; $($rest:tt)+) => {
        $crate::__flatbt_scope!(@expression $setup $control $nodes []; $($rest)+)
    };
    // Only the final .with(...) binds locals; preceding Rust expressions stay opaque.
    (@expression $setup:tt $control:ident [$($nodes:tt)*] [$($node:tt)+];
        . with ($($args:tt)*) ; $($rest:tt)*) => {
        $crate::__flatbt_scope!(@children $setup $control
            [$($nodes)* $crate::__flatbt_scope!(@args $setup [$($node)+] []; $($args)*),]; $($rest)*)
    };
    (@expression $setup:tt $control:ident [$($nodes:tt)*] [$($node:tt)+]; ; $($rest:tt)*) => {
        $crate::__flatbt_scope!(@children $setup $control
            [$($nodes)* $crate::scope::no_params($($node)+),]; $($rest)*)
    };
    (@expression $setup:tt $control:ident $nodes:tt [$($node:tt)*]; $next:tt $($rest:tt)*) => {
        $crate::__flatbt_scope!(@expression $setup $control $nodes [$($node)* $next]; $($rest)*)
    };
    (@args $setup:tt $node:tt [$($args:tt)*]; out $field:ident $(, $($rest:tt)*)?) => {
        $crate::__flatbt_scope!(@args $setup $node [$($args)* out $field,]; $($($rest)*)?)
    };
    (@args $setup:tt $node:tt [$($args:tt)*]; in $field:ident $(, $($rest:tt)*)?) => {
        $crate::__flatbt_scope!(@args $setup $node [$($args)* in $field,]; $($($rest)*)?)
    };
    (@args $setup:tt $node:tt [$($args:tt)*]; $field:ident $(, $($rest:tt)*)?) => {
        $crate::__flatbt_scope!(@args $setup $node [$($args)* in $field,]; $($($rest)*)?)
    };
    (@args $setup:tt [$node:expr] [];) => { $crate::scope::no_params($node) };
    (@args $setup:tt [$node:expr] [$($access:ident $field:ident,)+];) => {
        $crate::__flatbt_scope!(@bind $setup $node; $($access $field),+)
    };
    (@bind [$locals:ident $value:ident] $node:expr; in $field:ident) => {
        $crate::scope::bind($node, $crate::scope::read(|$value: &$locals| $value.$field.as_ref()))
    };
    (@bind [$locals:ident $value:ident] $node:expr; out $field:ident) => {
        $crate::scope::bind($node, $crate::scope::write(|$value: &mut $locals| &mut $value.$field))
    };
    (@bind [$locals:ident $value:ident] $node:expr; $($access:ident $field:ident),+) => {
        $crate::scope::bind($node, $crate::scope::params::<($($crate::__flatbt_scope!(@shape $access),)+), _, _>(
            |$value: &mut $locals| ::core::option::Option::Some(($($crate::__flatbt_scope!(@borrow $value $access $field),)+))
        ))
    };
    (@shape in) => { $crate::params::Read<_> };
    (@shape out) => { $crate::params::Write<_> };
    (@borrow $value:ident in $field:ident) => { $value.$field.as_ref()? };
    (@borrow $value:ident out $field:ident) => { &mut $value.$field };
    (@ $($invalid:tt)*) => { compile_error!("expected local declarations, then sequence { ... } or select { ... } with node expressions ending in ; and optional .with(local, out local) or leading with(local, out local) bindings") };
    ($($body:tt)*) => {
        $crate::__flatbt_scope!(@locals [__FlatbtLocals __flatbt_locals] [] []; $($body)*)
    };
}

/// The locals `scope!` declares. Two definitions, because a `cfg` inside the
/// expansion would read the caller's features rather than FlatBT's.
#[cfg(feature = "serde")]
#[doc(hidden)]
#[macro_export]
macro_rules! __flatbt_locals {
    ($locals:ident { $($field:ident: $ty:ty,)* }) => {
        #[derive(
            Default,
            Clone,
            $crate::snapshot::serde::Serialize,
            $crate::snapshot::serde::Deserialize,
        )]
        #[serde(crate = "flatbt::snapshot::serde")]
        struct $locals { $($field: $ty,)* }
    };
}

#[cfg(not(feature = "serde"))]
#[doc(hidden)]
#[macro_export]
macro_rules! __flatbt_locals {
    ($locals:ident { $($field:ident: $ty:ty,)* }) => {
        #[derive(Default)]
        struct $locals { $($field: $ty,)* }
    };
}
