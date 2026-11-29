//! Line and column positions for handwritten readers of the byte-offset AST.

use knuffel::ast::{Document, Node, SpannedNode, Value};
use knuffel::span::{LinePos, LineSpan, Span, Spanned};
use unicode_width::UnicodeWidthChar;

const TAB_COLUMNS: usize = 8;

pub(super) fn with_positions(document: Document<Span>, text: &str) -> Document<LineSpan> {
    let positions = SourcePositions::new(text);
    Document { nodes: document.nodes.into_iter().map(|node| positions.node(node)).collect() }
}

struct SourcePositions {
    // Between checkpoints, the column advances one per byte. A long line of
    // ordinary text takes one checkpoint regardless of how many spans it has.
    checkpoints: Vec<LinePos>,
}

impl SourcePositions {
    fn new(text: &str) -> Self {
        let mut checkpoint = LinePos { offset: 0, line: 0, column: 0 };
        let mut checkpoints = vec![checkpoint];
        let mut after_cr = false;
        for (offset, ch) in text.char_indices() {
            let byte_count = ch.len_utf8();
            let column = checkpoint.column + (offset - checkpoint.offset);
            let (line, next_column) = match ch {
                '\n' if after_cr => (checkpoint.line, column),
                '\r' | '\n' | '\x0C' | '\u{0085}' | '\u{2028}' | '\u{2029}' => (checkpoint.line + 1, 0),
                '\t' => (checkpoint.line, column + TAB_COLUMNS),
                ' '..='~' => (checkpoint.line, column + 1),
                _ => (checkpoint.line, column + ch.width().unwrap_or(0)),
            };
            if line != checkpoint.line || next_column != column + byte_count {
                checkpoint = LinePos { offset: offset + byte_count, line, column: next_column };
                checkpoints.push(checkpoint);
            }
            after_cr = ch == '\r';
        }
        Self { checkpoints }
    }

    fn position(&self, offset: usize) -> LinePos {
        let index = self.checkpoints.partition_point(|checkpoint| checkpoint.offset <= offset) - 1;
        let start = self.checkpoints[index];
        LinePos { offset, line: start.line, column: start.column + (offset - start.offset) }
    }

    fn attach<T>(&self, item: Spanned<T, Span>) -> Spanned<T, LineSpan> {
        item.map_span(|span| LineSpan(self.position(span.0), self.position(span.1)))
    }

    fn node(&self, node: SpannedNode<Span>) -> SpannedNode<LineSpan> {
        self.attach(node.map(|node| Node {
            type_name: node.type_name.map(|name| self.attach(name)),
            node_name: self.attach(node.node_name),
            arguments: node.arguments.into_iter().map(|value| self.value(value)).collect(),
            properties: node.properties.into_iter().map(|(key, value)| (self.attach(key), self.value(value))).collect(),
            children: node.children.map(|children| {
                self.attach(children.map(|nodes| nodes.into_iter().map(|node| self.node(node)).collect()))
            }),
        }))
    }

    fn value(&self, value: Value<Span>) -> Value<LineSpan> {
        Value { type_name: value.type_name.map(|name| self.attach(name)), literal: self.attach(value.literal) }
    }
}
