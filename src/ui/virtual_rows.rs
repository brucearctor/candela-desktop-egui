//! One virtual-list scroll state per table, kept in step with its rows.
//!
//! GPUI does not cull children a scroll container clips: an
//! `overflow_y_scrollbar` div lays out and paints every child on every scroll
//! frame. Tables therefore go through `list`, which measures each row once and
//! builds only the slice on screen. That state lives here so a page does not
//! have to know how `ListState` wants to be told about a changed row set.

use gpui_kit::*;

/// The scroll state of one table, plus the row set it currently describes.
pub struct RowsList {
    state: ListState,
    count: usize,
    /// The row whose taller (expanded) height the state was last told about.
    /// Heights are cached by index, so a row that grows must be re-measured.
    expanded: Option<String>,
    row_height: Pixels,
}

impl RowsList {
    /// `row_height` is only a hint for the scrollbar thumb: it sizes the thumb
    /// before any row has been measured, and real heights replace it as rows
    /// render.
    pub fn new(row_height: Pixels) -> Self {
        Self {
            state: ListState::new(0, ListAlignment::Top, px(0.))
                .with_uniform_item_height(row_height),
            count: 0,
            expanded: None,
            row_height,
        }
    }

    /// The state to hand to `list`. Cloning shares the same tree.
    pub fn state(&self) -> ListState {
        self.state.clone()
    }

    /// Reconciles the state with the rows the page is about to show. `index_of`
    /// maps an expanded span id to its current row index; it is only called
    /// when the expanded row changed.
    pub fn sync(
        &mut self,
        count: usize,
        expanded: Option<&str>,
        index_of: impl Fn(&str) -> Option<usize>,
    ) {
        if self.count != count {
            // The row set changed, so every cached height is stale. The scroll
            // anchor is re-applied afterwards: a poll that adds one span should
            // not throw the reader back to the top of the table.
            let anchor = self.state.logical_scroll_top();
            self.state.reset_with_uniform_height(count, self.row_height);
            self.state.scroll_to(anchor);
            self.count = count;
            self.expanded = expanded.map(str::to_owned);
            return;
        }

        if self.expanded.as_deref() != expanded {
            let previous = self.expanded.clone();
            for id in [previous.as_deref(), expanded].into_iter().flatten() {
                if let Some(index) = index_of(id) {
                    // Mark just this row unmeasured; the anchor keeps its place,
                    // so expanding does not scroll the table away from the click.
                    self.state.splice(index..index + 1, 1);
                }
            }
            self.expanded = expanded.map(str::to_owned);
        }
    }
}
