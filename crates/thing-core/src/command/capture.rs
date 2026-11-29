//! Captures: the values an invocation carries, read at the user's action from the drafts over the
//! bound values. An input beside a button in a Repeat row is found by scope: the activating node's
//! innermost instance first, then outward, then the declared id itself.

use std::collections::HashMap;

use thing_contract::{BoolValue, CapturedInput, ChoiceValue, CommandDecl, InputKind, InputValue, Node, NodeId, NumberValue, TextValue};

use crate::bind::{Bound, BoundTree, Field};
use crate::input::Drafts;

/// What the captures of one command came to: the values to send, and the drafts they were read from
/// (laid id and the value the table held), which a completed result clears if still held.
pub(super) struct Captured {
    pub inputs: Vec<CapturedInput>,
    pub held: Vec<(NodeId, InputValue)>,
}

/// The laid id of `declared` as seen from a node whose enclosing instance prefixes are `scope`
/// (innermost first): the most specific one the tree holds.
pub(super) fn laid_id(index: &HashMap<&NodeId, &Node>, scope: &[String], declared: &NodeId) -> Option<NodeId> {
    (0..=scope.len())
        .map(|start| NodeId::new(format!("{}{}", scope[start..].concat(), declared.as_str())))
        .find(|candidate| index.contains_key(candidate))
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|value| value.is_finite())
}

/// The value one input sends: its draft when it has one of the right kind, else what it is bound to.
fn value(tree: &BoundTree, drafts: &Drafts, surface: &str, laid: &NodeId, node: &Node) -> Option<InputValue> {
    let draft = drafts.get(surface, laid);
    let bound = |field| tree.value(laid, field);
    match node {
        Node::Toggle(_) => match (draft, bound(Field::Checked)) {
            (Some(InputValue::Bool(held)), _) => Some(InputValue::Bool(held.clone())),
            (_, Some(Bound::Bool(checked))) => Some(InputValue::Bool(BoolValue { value: *checked })),
            _ => None,
        },
        Node::Slider(_) => match (draft, bound(Field::Value)) {
            (Some(InputValue::Number(held)), _) => Some(InputValue::Number(held.clone())),
            (_, Some(Bound::Number(at))) => Some(InputValue::Number(NumberValue { value: *at })),
            _ => None,
        },
        Node::Select(_) => match (draft, bound(Field::Selected)) {
            (Some(InputValue::Choice(held)), _) => Some(InputValue::Choice(held.clone())),
            (_, Some(Bound::Text(selected))) => Some(InputValue::Choice(ChoiceValue { value: selected.clone() })),
            _ => None,
        },
        Node::TextInput(input) => {
            let initial = match bound(Field::Initial) {
                Some(Bound::Text(text)) => Some(text.as_str()),
                _ => None,
            };
            match input.input_kind {
                InputKind::Text => match (draft, initial) {
                    (Some(InputValue::Text(held)), _) => Some(InputValue::Text(held.clone())),
                    (_, Some(text)) => Some(InputValue::Text(TextValue { value: text.to_string() })),
                    _ => None,
                },
                InputKind::Number => {
                    let typed = match draft {
                        Some(InputValue::Text(held)) => number(&held.value),
                        Some(InputValue::Number(held)) => Some(held.value).filter(|value| value.is_finite()),
                        _ => initial.and_then(number),
                    };
                    typed.map(|value| InputValue::Number(NumberValue { value }))
                }
            }
        }
        _ => None,
    }
}

/// The captures of `decl`, in declared order, resolved from the scope of the activating node. The
/// error is the declared id of the first capture with no value to send.
pub(super) fn capture(tree: &BoundTree, drafts: &Drafts, surface: &str, scope: &[String], decl: &CommandDecl) -> Result<Captured, NodeId> {
    let index = tree.index();
    let mut captured = Captured { inputs: Vec::new(), held: Vec::new() };
    for declared in &decl.captures {
        let laid = laid_id(&index, scope, declared).ok_or_else(|| declared.clone())?;
        let node = index.get(&laid).ok_or_else(|| declared.clone())?;
        let value = value(tree, drafts, surface, &laid, node).ok_or_else(|| declared.clone())?;
        captured.inputs.push(CapturedInput { node: declared.clone(), value });
        if let Some(draft) = drafts.get(surface, &laid) {
            captured.held.push((laid, draft.clone()));
        }
    }
    Ok(captured)
}

/// The value a change input takes, or why it takes none. A slider is a range input: a value that is
/// not finite is refused, and a finite one outside its range is clamped to it. A select takes only an
/// option it declares (bound options included, as bound for this node).
pub(super) fn change(tree: &BoundTree, laid: &NodeId, node: &Node, value: &InputValue) -> Result<InputValue, &'static str> {
    match (node, value) {
        (Node::Slider(slider), InputValue::Number(at)) => {
            if !at.value.is_finite() {
                return Err("the slider value is not a finite number");
            }
            Ok(InputValue::Number(NumberValue { value: at.value.max(slider.min).min(slider.max) }))
        }
        (Node::Select(_), InputValue::Choice(chosen)) => match tree.value(laid, Field::Options) {
            Some(Bound::Options(options)) if options.iter().any(|option| option.value == chosen.value) => Ok(value.clone()),
            _ => Err("the choice names no declared option"),
        },
        _ => Ok(value.clone()),
    }
}
