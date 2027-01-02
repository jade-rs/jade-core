//! Operators one after another.
//!
//! `1+2+3` parses to `(1+2)+3`, so a formula of thousands of operators in a row
//! is a tree as deep, which would exhaust the stack if followed recursively.
//! What follows formulas goes along their chains in a loop instead: a chain is
//! a node, its first operand, the first operand of that and so on.

use super::Node;

/// How many operators in a row are followed recursively, which takes no
/// allocation.
const SHORT: usize = 4;

impl Node {
    #[inline]
    fn first_operand(&self) -> Option<&Node> {
        match self {
            Node::OpConcatenateKind { left, .. }
            | Node::OpSumKind { left, .. }
            | Node::OpProductKind { left, .. }
            | Node::OpPowerKind { left, .. }
            | Node::CompareKind { left, .. }
            | Node::UnaryKind { right: left, .. } => Some(left),
            _ => None,
        }
    }

    /// The nodes of the chain starting here that have a first operand, the
    /// outermost first; `None` if they are few.
    #[inline]
    pub(crate) fn long_chain(&self) -> Option<Vec<&Node>> {
        let mut node = self;
        for _ in 0..SHORT {
            node = node.first_operand()?;
        }
        Some(self.chain())
    }

    #[cold]
    fn chain(&self) -> Vec<&Node> {
        let mut chain = Vec::new();
        let mut node = self;
        while let Some(operand) = node.first_operand() {
            chain.push(node);
            node = operand;
        }
        chain
    }

    /// Computes something for a node from what it is for its first operand.
    /// `step` computes it for a node, given that if it is known already.
    #[inline]
    pub(crate) fn fold_chain<T>(&self, mut step: impl FnMut(&Node, Option<T>) -> T) -> T {
        let Some(chain) = self.long_chain() else {
            return step(self, None);
        };
        let mut known = None;
        for node in chain.into_iter().rev() {
            known = Some(step(node, known));
        }
        match known {
            Some(known) => known,
            None => step(self, None),
        }
    }

    /// What the operators of the chain starting here are applied to, in the
    /// order it is written in. Just the node itself if it is no operator.
    pub(crate) fn operands(&self) -> Vec<&Node> {
        let mut operands = Vec::new();
        let mut node = self;
        loop {
            match node {
                Node::OpConcatenateKind { left, right }
                | Node::OpSumKind { left, right, .. }
                | Node::OpProductKind { left, right, .. }
                | Node::OpPowerKind { left, right }
                | Node::CompareKind { left, right, .. } => {
                    operands.push(&**right);
                    node = left;
                }
                Node::UnaryKind { right, .. } => node = right,
                _ => break,
            }
        }
        operands.push(node);
        operands.reverse();
        operands
    }

    /// [`Self::operands`], to be changed.
    pub(crate) fn operands_mut(&mut self) -> Vec<&mut Node> {
        let mut operands = Vec::new();
        let mut node = self;
        loop {
            match node {
                Node::OpConcatenateKind { left, right }
                | Node::OpSumKind { left, right, .. }
                | Node::OpProductKind { left, right, .. }
                | Node::OpPowerKind { left, right }
                | Node::CompareKind { left, right, .. } => {
                    operands.push(&mut **right);
                    node = left;
                }
                Node::UnaryKind { right, .. } => node = right,
                other => {
                    operands.push(other);
                    break;
                }
            }
        }
        operands.reverse();
        operands
    }
}

impl Clone for Node {
    fn clone(&self) -> Self {
        self.fold_chain(Node::clone_with_operand)
    }
}

impl Node {
    /// A clone whose first operand is `operand`, if given.
    fn clone_with_operand(&self, operand: Option<Node>) -> Node {
        let first = |node: &Node| Box::new(operand.unwrap_or_else(|| node.clone()));
        match self {
            Node::BooleanKind(value) => Node::BooleanKind(*value),
            Node::NumberKind(value) => Node::NumberKind(*value),
            Node::StringKind(value) => Node::StringKind(value.clone()),
            Node::ReferenceKind {
                sheet_name,
                sheet_index,
                absolute_row,
                absolute_column,
                row,
                column,
            } => Node::ReferenceKind {
                sheet_name: sheet_name.clone(),
                sheet_index: *sheet_index,
                absolute_row: *absolute_row,
                absolute_column: *absolute_column,
                row: *row,
                column: *column,
            },
            Node::RangeKind {
                sheet_name,
                sheet_index,
                absolute_row1,
                absolute_column1,
                row1,
                column1,
                absolute_row2,
                absolute_column2,
                row2,
                column2,
            } => Node::RangeKind {
                sheet_name: sheet_name.clone(),
                sheet_index: *sheet_index,
                absolute_row1: *absolute_row1,
                absolute_column1: *absolute_column1,
                row1: *row1,
                column1: *column1,
                absolute_row2: *absolute_row2,
                absolute_column2: *absolute_column2,
                row2: *row2,
                column2: *column2,
            },
            Node::WrongReferenceKind {
                sheet_name,
                absolute_row,
                absolute_column,
                row,
                column,
            } => Node::WrongReferenceKind {
                sheet_name: sheet_name.clone(),
                absolute_row: *absolute_row,
                absolute_column: *absolute_column,
                row: *row,
                column: *column,
            },
            Node::WrongRangeKind {
                sheet_name,
                absolute_row1,
                absolute_column1,
                row1,
                column1,
                absolute_row2,
                absolute_column2,
                row2,
                column2,
            } => Node::WrongRangeKind {
                sheet_name: sheet_name.clone(),
                absolute_row1: *absolute_row1,
                absolute_column1: *absolute_column1,
                row1: *row1,
                column1: *column1,
                absolute_row2: *absolute_row2,
                absolute_column2: *absolute_column2,
                row2: *row2,
                column2: *column2,
            },
            Node::ReferenceUnion(value) => Node::ReferenceUnion(value.clone()),
            Node::OpRangeKind { left, right } => Node::OpRangeKind {
                left: left.clone(),
                right: right.clone(),
            },
            Node::Range3DKind {
                first_name,
                last_name,
                first_sheet,
                last_sheet,
                range,
            } => Node::Range3DKind {
                first_name: first_name.clone(),
                last_name: last_name.clone(),
                first_sheet: *first_sheet,
                last_sheet: *last_sheet,
                range: range.clone(),
            },
            Node::OpConcatenateKind { left, right } => Node::OpConcatenateKind {
                left: first(left),
                right: right.clone(),
            },
            Node::OpSumKind {
                kind,
                left,
                right,
                parenthesized,
            } => Node::OpSumKind {
                kind: kind.clone(),
                left: first(left),
                right: right.clone(),
                parenthesized: *parenthesized,
            },
            Node::OpProductKind { kind, left, right } => Node::OpProductKind {
                kind: kind.clone(),
                left: first(left),
                right: right.clone(),
            },
            Node::OpPowerKind { left, right } => Node::OpPowerKind {
                left: first(left),
                right: right.clone(),
            },
            Node::FunctionKind { kind, args } => Node::FunctionKind {
                kind: kind.clone(),
                args: args.clone(),
            },
            Node::LambdaDefKind { parameters, body } => Node::LambdaDefKind {
                parameters: parameters.clone(),
                body: body.clone(),
            },
            Node::LambdaCallKind { lambda, args } => Node::LambdaCallKind {
                lambda: lambda.clone(),
                args: args.clone(),
            },
            Node::NamedFunctionKind { id, name, args } => Node::NamedFunctionKind {
                id: *id,
                name: name.clone(),
                args: args.clone(),
            },
            Node::ArrayKind(value) => Node::ArrayKind(value.clone()),
            Node::DefinedNameKind(name, qualifier) => {
                Node::DefinedNameKind(name.clone(), qualifier.clone())
            }
            Node::TableNameKind(value) => Node::TableNameKind(value.clone()),
            Node::NamedVariableKind { name, id } => Node::NamedVariableKind {
                name: name.clone(),
                id: *id,
            },
            Node::ImplicitIntersection { automatic, child } => Node::ImplicitIntersection {
                automatic: *automatic,
                child: child.clone(),
            },
            Node::SpillRangeOperator { child } => Node::SpillRangeOperator {
                child: child.clone(),
            },
            Node::CompareKind { kind, left, right } => Node::CompareKind {
                kind: kind.clone(),
                left: first(left),
                right: right.clone(),
            },
            Node::UnaryKind { kind, right } => Node::UnaryKind {
                kind: kind.clone(),
                right: first(right),
            },
            Node::ErrorKind(value) => Node::ErrorKind(value.clone()),
            Node::ParseErrorKind {
                formula,
                message,
                position,
                expecting,
            } => Node::ParseErrorKind {
                formula: formula.clone(),
                message: message.clone(),
                position: *position,
                expecting: expecting.clone(),
            },
            Node::EmptyArgKind => Node::EmptyArgKind,
        }
    }
}
