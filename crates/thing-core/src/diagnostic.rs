//! What core says about a document it could not take whole. The code set is closed: a later
//! cut adds its codes as reviewed changes, never as free strings.

use thing_contract::NodeId;

/// Why a document, or one node of it, was not taken as authored.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Code {
    /// The port refused the composition's bytes. A refusal is never absence.
    DecodeRefused,
    /// No composition is published at the named address.
    UnresolvedUse,
    /// A composition that uses itself through others, or a chain deeper than the limit.
    CompositionCycle,
    /// An argument, a body or a composition record that does not fit its Use.
    CompositionInvalid,
    /// A command no surface declaration names.
    UndeclaredCommand,
    /// Two nodes of the expanded tree share an id.
    DuplicateNodeId,
    /// A Param or a Slot outside any composition.
    UnboundParam,
    /// The expanded tree has too many nodes or is deeper than the depth rule.
    ExpansionLimit,
    /// The input nests deeper than the expander can recurse. A stack bound, not the depth rule: the depth
    /// rule is judged on the finished tree and reports ExpansionLimit.
    TooDeepToResolve,
    /// A state record held under another schema than the Bind names.
    BindSchemaMismatch,
    /// An Image names a catalog or an asset the catalog does not hold.
    AssetMissing,
    /// A member path names a member the value does not have.
    BindMemberMissing,
    /// A value of another type than its site takes; no value is coerced.
    BindTypeMismatch,
    /// Two items of one Repeat share a key.
    RepeatKeyDuplicate,
    /// A surface offered at a version at or below one already offered; the held tree stays.
    StaleVersionIgnored,
    /// A style slot holding a value its CSS counterpart forbids; the slot took its initial value.
    StyleValueInvalid,
    /// A laid node reaches past the precision bound: the layout is refused, never rounded.
    LayoutOutOfRange,
    /// An Overlay anchored to a node that is not laid (hidden or absent); it was placed against the viewport.
    OverlayAnchorMissing,
    /// A colour or text token the theme does not hold; it drew as the fallback colour.
    ThemeTokenUnknown,
}

impl Code {
    /// Whether the fault leaves no tree (the whole document is refused) or only a placeholder.
    pub fn refuses_document(self) -> bool {
        matches!(self, Code::UndeclaredCommand | Code::DuplicateNodeId | Code::UnboundParam | Code::ExpansionLimit | Code::TooDeepToResolve)
    }
}

/// One fault. `detail` names the fault and never carries a state value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: Code,
    /// The record key of the surface the fault is in.
    pub surface: String,
    pub node: Option<NodeId>,
    pub detail: String,
}
