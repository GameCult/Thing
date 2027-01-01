//! Captures: the values an invocation carries, read at the user's action from the drafts over the
//! bound values. An input beside a button in a Repeat row is found by scope: the activating node's
//! innermost instance first, then outward, then the declared id itself.

use std::collections::HashMap;

use thing_contract::{BoolValue, CapturedInput, ChoiceValue, CommandDecl, FiniteF64, InputKind, InputValue, Node, NumberValue, TextValue};

use crate::bind::{Bound, BoundTree, Field};
use crate::input::Drafts;

/// What the captures of one command came to: the values to send, and the drafts they were read from
/// (laid id and the value the table held), which a completed result clears if still held.
pub(super) struct Captured {
    pub inputs: Vec<CapturedInput>,
    pub held: Vec<(String, InputValue)>,
}

/// The laid id of `declared` as seen from a node whose enclosing instance prefixes are `scope`
/// (innermost first): the most specific one the tree holds.
pub(super) fn laid_id(index: &HashMap<&String, &Node>, scope: &[String], declared: &str) -> Option<String> {
    (0..=scope.len())
        .map(|start| format!("{}{}", scope[start..].concat(), declared))
        .find(|candidate| index.contains_key(candidate))
}

fn number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|value| value.is_finite())
}

/// The value one input sends: its draft when it has one of the right kind, else what it is bound to.
/// When `allow_partial_number` is true (`Lane::LiveValue`), a `TextInput` with `InputKind::Number`
/// whose draft or initial text is not yet a valid finite number falls back to sending the raw
/// `InputValue::Text` instead of returning `None`.
fn value_with_mode(
    tree: &BoundTree,
    drafts: &Drafts,
    surface: &str,
    laid: &str,
    node: &Node,
    allow_partial_number: bool,
) -> Option<InputValue> {
    let draft = drafts.get(surface, laid);
    let bound = |field| tree.value(laid, field);
    match node {
        Node::Toggle(_) => match (draft, bound(Field::Checked)) {
            (Some(InputValue::Bool(held)), _) => Some(InputValue::Bool(held.clone())),
            (_, Some(Bound::Bool(checked))) => Some(InputValue::Bool(BoolValue { value: *checked })),
            _ => None,
        },
        Node::Slider(_) => match (draft, bound(Field::Value)) {
            (Some(InputValue::Number(held)), _) => Some(InputValue::Number(*held)),
            (_, Some(Bound::Number(at))) => FiniteF64::try_new(*at).ok().map(|value| InputValue::Number(NumberValue { value })),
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
                InputKind::Text | InputKind::Password => {
                    let has_value = matches!(draft, Some(InputValue::Text(_))) || initial.is_some();
                    if has_value {
                        let clamped = crate::input::edit::shown_clamped(tree, Some(drafts), laid);
                        Some(InputValue::Text(TextValue { value: clamped }))
                    } else {
                        None
                    }
                }
                InputKind::Number => {
                    let max_len = crate::input::edit::max_length_of(input);
                    let clamp = |s: &str| -> String {
                        match max_len {
                            Some(limit) => crate::input::edit::truncate_chars(s, limit).to_string(),
                            None => s.to_string(),
                        }
                    };
                    let typed = match draft {
                        Some(InputValue::Text(held)) => number(&clamp(&held.value)),
                        Some(InputValue::Number(held)) => Some(held.value.get()).filter(|value| value.is_finite()),
                        _ => initial.and_then(|s| number(&clamp(s))),
                    };
                    if let Some(value) = typed.and_then(|value| FiniteF64::try_new(value).ok()) {
                        Some(InputValue::Number(NumberValue { value }))
                    } else if allow_partial_number {
                        let raw = match draft {
                            Some(InputValue::Text(held)) => Some(clamp(&held.value)),
                            _ => initial.map(clamp),
                        }?;
                        Some(InputValue::Text(TextValue { value: raw }))
                    } else {
                        None
                    }
                }
            }
        }
        _ => None,
    }
}

fn value(tree: &BoundTree, drafts: &Drafts, surface: &str, laid: &str, node: &Node) -> Option<InputValue> {
    value_with_mode(tree, drafts, surface, laid, node, false)
}

/// Capture for `Lane::LiveValue` (`on_change` / `on_scrub`): resolves any declared `captures`
/// (allowing partial `InputKind::Number` text on `self_laid`), and auto-attaches `self_declared`
/// if not already listed.
#[allow(clippy::too_many_arguments)]
pub(super) fn capture_live(
    tree: &BoundTree,
    drafts: &Drafts,
    surface: &str,
    scope: &[String],
    decl: &CommandDecl,
    self_laid: &str,
    self_declared: &str,
    self_node: &Node,
) -> Result<Captured, String> {
    let index = tree.index();
    let mut captured = Captured { inputs: Vec::new(), held: Vec::new() };
    let mut saw_self = false;
    for declared in &decl.captures {
        let laid = laid_id(&index, scope, declared).ok_or_else(|| declared.clone())?;
        let node = index.get(&laid).ok_or_else(|| declared.clone())?;
        let is_self = laid == self_laid;
        if is_self {
            saw_self = true;
        }
        let value = value_with_mode(tree, drafts, surface, &laid, node, is_self).ok_or_else(|| declared.clone())?;
        captured.inputs.push(CapturedInput { node: declared.clone(), value });
    }
    if !saw_self {
        let value = value_with_mode(tree, drafts, surface, self_laid, self_node, true)
            .ok_or_else(|| self_declared.to_string())?;
        captured.inputs.push(CapturedInput { node: self_declared.to_string(), value });
    }
    Ok(captured)
}

/// The captures of `decl`, in declared order, resolved from the scope of the activating node. The
/// error is the declared id of the first capture with no value to send.
pub(super) fn capture(tree: &BoundTree, drafts: &Drafts, surface: &str, scope: &[String], decl: &CommandDecl) -> Result<Captured, String> {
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
pub(super) fn change(tree: &BoundTree, laid: &str, node: &Node, value: &InputValue) -> Result<InputValue, &'static str> {
    match (node, value) {
        (Node::Slider(slider), InputValue::Number(at)) => {
            let v = at.value.get();
            if !v.is_finite() {
                return Err("the slider value is not a finite number");
            }
            let clamped = v.max(slider.min.get()).min(slider.max.get());
            let fin = FiniteF64::try_new(clamped).map_err(|_| "the slider value is not a finite number")?;
            Ok(InputValue::Number(NumberValue { value: fin }))
        }
        (Node::Select(_), InputValue::Choice(chosen)) => match tree.value(laid, Field::Options) {
            Some(Bound::Options(options)) if options.iter().any(|option| option.value == chosen.value) => Ok(value.clone()),
            _ => Err("the choice names no declared option"),
        },
        _ => Ok(value.clone()),
    }
}
