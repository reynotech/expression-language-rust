//! Source positions of the nodes of a parsed expression.
//!
//! [`Node`] carries no positions (its shape is matched on by user
//! code), so they live in a side table: [`Parser::parse_with_spans`] returns a
//! [`SpanMap`] next to the tree, with the [`Span`] of every node.
//!
//! # Node indexes
//!
//! A [`SpanMap`] is addressed by the **pre-order index** of a node: the root
//! is `0`, then each node is followed by its subtrees in the order of
//! [`Node::children`](crate::Node::children). For `a + f(b)` the order is
//! `a + f(b)` (0), `a` (1), `f(b)` (2), `b` (3). The same order is used by
//! [`Node::pre_order`](crate::Node::pre_order), by
//! [`NodeContext::index`](crate::visitor::NodeContext::index) and by
//! [`Analysis`](crate::analysis::Analysis), so the three can be combined.
//!
//! # What a span covers
//!
//! The span of a node runs from its first to its last token. Parentheses
//! belong to the node only when something larger swallows them: in
//! `(a + b) * c` the `a + b` node covers `a + b`, while the `*` node covers
//! the whole expression. A call covers its name and arguments, an access
//! `a.b(c)` covers the receiver too.
//!
//! Some nodes do not exist in the source: the implicit integer keys of a list
//! literal (`[x, y]` has the keys `0` and `1`) and the implicit `null` of a
//! ternary without an else branch (`a ? b`). They get an *empty* span (see
//! [`Span::is_empty`]) at the start of the value they belong to, or at the end
//! of the `then` branch.
//!
//! Besides the span, every node may have a *head*: the span of the token that
//! operates the node, i.e. the operator of a unary or binary operation, the
//! `?` of a conditional, the `??` of a null coalescing, the name of a
//! function call and the `.`, `?.` or `[` of an attribute access.
//!
//! # Offsets
//!
//! Offsets are 0-based and half-open. A [`Span`] gives them as UTF-8 **byte**
//! offsets (to slice the source in Rust) and as **UTF-16 code unit** offsets
//! (the units of a JavaScript string, an LSP position or a CodeMirror
//! document).
//!
//! ```
//! use expression_language::{Lexer, Parser};
//!
//! let source = "ñ + order.total";
//! let stream = Lexer::new().tokenize_with_spans(source)?;
//! let (node, spans) = Parser::default().parse_with_spans(stream, &[], 3)?;
//!
//! let root = spans.get(0).unwrap();
//! assert_eq!(root.slice(source), "ñ + order.total");
//! // `ñ` is two bytes but one UTF-16 unit
//! let order = spans.get(2).unwrap();
//! assert_eq!(order.slice(source), "order.total");
//! assert_eq!((order.start, order.end), (5, 16));
//! assert_eq!((order.utf16_start, order.utf16_end), (4, 15));
//! # let _ = node;
//! # Ok::<(), expression_language::Error>(())
//! ```
//!
//! [`Parser::parse_with_spans`]: crate::Parser::parse_with_spans

use crate::node::Node;

/// A region of the source text, in bytes and in UTF-16 code units.
///
/// Offsets are 0-based and half-open (`start..end`). With JSON, the fields
/// are `start`, `end`, `utf16_start` and `utf16_end`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Span {
    /// First byte of the region.
    pub start: usize,
    /// One past the last byte of the region.
    pub end: usize,
    /// First UTF-16 code unit of the region.
    pub utf16_start: usize,
    /// One past the last UTF-16 code unit of the region.
    pub utf16_end: usize,
}

impl Span {
    /// A span from byte offsets of `source`, computing the UTF-16 ones.
    ///
    /// # Panics
    ///
    /// When the offsets are not on character boundaries of `source`.
    ///
    /// ```
    /// use expression_language::Span;
    ///
    /// let span = Span::from_bytes("é + b", 5, 6);
    /// assert_eq!((span.utf16_start, span.utf16_end), (4, 5));
    /// ```
    pub fn from_bytes(source: &str, start: usize, end: usize) -> Span {
        let utf16 = |offset: usize| source[..offset].encode_utf16().count();
        Span {
            start,
            end,
            utf16_start: utf16(start),
            utf16_end: utf16(end),
        }
    }

    /// The text of the source this span covers.
    ///
    /// ```
    /// use expression_language::Span;
    ///
    /// assert_eq!(Span::from_bytes("abc + d", 6, 7).slice("abc + d"), "d");
    /// ```
    pub fn slice<'a>(&self, source: &'a str) -> &'a str {
        &source[self.start..self.end]
    }

    /// The length in bytes.
    pub fn len(&self) -> usize {
        self.end - self.start
    }

    /// Whether the span covers nothing (the nodes that are not in the source).
    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }

    /// Whether `other` lies inside this span.
    pub fn contains(&self, other: &Span) -> bool {
        self.start <= other.start && other.end <= self.end
    }
}

/// The [`Span`] of every node of a tree, by pre-order index. See the
/// [module documentation](self) for the indexing and what spans cover.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SpanMap {
    spans: Vec<Span>,
    heads: Vec<Option<Span>>,
}

impl SpanMap {
    /// The number of nodes (and so of spans).
    pub fn len(&self) -> usize {
        self.spans.len()
    }

    /// Whether the map is empty (it never is for a parsed expression).
    pub fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }

    /// The span of the node with the given pre-order index.
    pub fn get(&self, index: usize) -> Option<Span> {
        self.spans.get(index).copied()
    }

    /// The span of the token that operates the node, see the
    /// [module documentation](self).
    pub fn head(&self, index: usize) -> Option<Span> {
        self.heads.get(index).copied().flatten()
    }

    /// All the spans, by pre-order index.
    pub fn spans(&self) -> &[Span] {
        &self.spans
    }

    /// Pairs every node of `root` with its span, in pre-order.
    ///
    /// `root` must be the tree this map was produced with.
    ///
    /// ```
    /// use expression_language::{Lexer, Parser};
    ///
    /// let source = "a + 1";
    /// let stream = Lexer::new().tokenize_with_spans(source)?;
    /// let (root, spans) = Parser::default().parse_with_spans(stream, &[], 3)?;
    /// let texts: Vec<&str> = spans
    ///     .annotate(&root)
    ///     .into_iter()
    ///     .map(|(_, span)| span.slice(source))
    ///     .collect();
    /// assert_eq!(texts, ["a + 1", "a", "1"]);
    /// # Ok::<(), expression_language::Error>(())
    /// ```
    pub fn annotate<'a>(&self, root: &'a Node) -> Vec<(&'a Node, Span)> {
        root.pre_order()
            .into_iter()
            .zip(self.spans.iter().copied())
            .collect()
    }

    /// Builds the map from the entries the parser recorded in creation order,
    /// which is the post-order of the tree (see `parser.rs`).
    pub(crate) fn from_post_order(
        entries: Vec<Entry>,
        root: &Node,
        source: &str,
    ) -> Option<SpanMap> {
        // post-order index of every node, by pre-order index
        fn assign(node: &Node, post: &mut usize, out: &mut Vec<usize>) {
            let slot = out.len();
            out.push(0);
            for child in node.children() {
                assign(child, post, out);
            }
            out[slot] = *post;
            *post += 1;
        }
        let mut order = Vec::with_capacity(entries.len());
        assign(root, &mut 0, &mut order);
        if order.len() != entries.len() {
            return None;
        }

        let ascii = source.is_ascii();
        // UTF-16 offset of every byte offset (only needed for non-ASCII text)
        let units: Vec<usize> = if ascii {
            Vec::new()
        } else {
            let mut units = vec![0usize; source.len() + 1];
            let mut acc = 0usize;
            for (i, ch) in source.char_indices() {
                for slot in units.iter_mut().skip(i).take(ch.len_utf8()) {
                    *slot = acc;
                }
                acc += ch.len_utf16();
            }
            units[source.len()] = acc;
            units
        };
        let unit = |offset: usize| if ascii { offset } else { units[offset] };
        let span = |(start, end): (usize, usize)| Span {
            start,
            end,
            utf16_start: unit(start),
            utf16_end: unit(end),
        };

        let mut spans = Vec::with_capacity(order.len());
        let mut heads = Vec::with_capacity(order.len());
        for post in order {
            let entry = &entries[post];
            spans.push(span(entry.span));
            heads.push(entry.head.map(span));
        }
        Some(SpanMap { spans, heads })
    }
}

/// What the parser records for a node: its byte span and its head.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Entry {
    pub(crate) span: (usize, usize),
    pub(crate) head: Option<(usize, usize)>,
}
