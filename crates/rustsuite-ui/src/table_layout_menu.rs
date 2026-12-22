//! The menu every table's kebab opens: show or hide each column, restore the default layout.

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::table::{Column, TableDelegate, TableState};
use gpui_kit::*;

use crate::glyphs;
use crate::theme::palette;

#[derive(Clone)]
pub struct TableLayout {
    shown: Vec<Column>,
    hidden: Vec<Column>,
    default: Vec<Column>,
}

impl TableLayout {
    /// `columns` is also the default layout.
    pub fn new(columns: Vec<Column>) -> Self {
        TableLayout { default: columns.clone(), shown: columns, hidden: Vec::new() }
    }

    pub fn columns(&self) -> &[Column] {
        &self.shown
    }

    /// The columns shown, in order, then the hidden ones, each with whether it is shown.
    pub fn all(&self) -> Vec<(&Column, bool)> {
        self.shown.iter().map(|c| (c, true)).chain(self.hidden.iter().map(|c| (c, false))).collect()
    }

    /// A column shown again comes back at the end; the last one shown cannot be hidden. Returns
    /// whether anything changed.
    pub fn set_shown(&mut self, key: &str, shown: bool) -> bool {
        let (from, to) = if shown { (&mut self.hidden, &mut self.shown) } else { (&mut self.shown, &mut self.hidden) };
        if !shown && from.len() <= 1 {
            return false;
        }
        let Some(i) = from.iter().position(|c| c.key == key) else { return false };
        to.push(from.remove(i));
        true
    }

    fn restore_default(&mut self) {
        self.shown = self.default.clone();
        self.hidden.clear();
    }

    fn label(&self, c: &Column) -> String {
        if !c.name.trim().is_empty() {
            return c.name.to_string();
        }
        let n = self.default.iter().position(|d| d.key == c.key).unwrap_or(0);
        format!("(column {})", n + 1)
    }
}

pub trait HasTableLayout: TableDelegate {
    fn table_layout(&mut self) -> &mut TableLayout;
}

fn change<D: HasTableLayout>(table: &Entity<TableState<D>>, cx: &mut App, f: impl FnOnce(&mut TableLayout)) {
    table.update(cx, |t, cx| {
        f(t.delegate_mut().table_layout());
        t.refresh(cx);
        cx.notify();
    });
}

pub fn build<D: HasTableLayout>(menu: PopupMenu, table: &Entity<TableState<D>>, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let muted = palette().muted;
    let layout = table.update(cx, |t, _| t.delegate_mut().table_layout().clone());
    let items: Vec<(SharedString, String, bool)> = layout.all().into_iter().map(|(c, on)| (c.key.clone(), layout.label(c), on)).collect();
    let t_layout = table.clone();
    menu.submenu_with_icon(Some(glyphs::copy(14.0, muted).icon()), "Table layout", window, cx, move |mut m, _, _| {
        for (key, label, on) in items.iter().cloned() {
            let t = t_layout.clone();
            m = m.item(PopupMenuItem::new(label).checked(on).on_click(move |_, _, cx| {
                change(&t, cx, |l| {
                    l.set_shown(&key, !on);
                })
            }));
        }
        let t = t_layout.clone();
        m.separator().item(PopupMenuItem::new("Restore default layout").on_click(move |_, _, cx| change(&t, cx, TableLayout::restore_default)))
    })
}

#[cfg(test)]
mod tests {
    // Not `super::*`: GPUI's own `test` attribute would come with it.
    use super::TableLayout;
    use gpui_kit::component::table::Column;

    fn layout() -> TableLayout {
        TableLayout::new(vec![Column::new("a", "A"), Column::new("b", ""), Column::new("c", "C")])
    }

    #[test]
    fn hide_show_restore() {
        let mut l = layout();
        assert!(l.set_shown("a", false));
        assert_eq!(l.columns().iter().map(|c| c.key.as_ref()).collect::<Vec<_>>(), ["b", "c"]);
        assert!(l.set_shown("c", false));
        assert!(!l.set_shown("b", false));
        assert!(l.set_shown("a", true));
        assert_eq!(l.columns().iter().map(|c| c.key.as_ref()).collect::<Vec<_>>(), ["b", "a"]);
        assert_eq!(l.all().iter().map(|(c, on)| (c.key.to_string(), *on)).collect::<Vec<_>>(), [("b".into(), true), ("a".into(), true), ("c".into(), false)]);
        assert_eq!(l.label(&l.columns()[0].clone()), "(column 2)");
        l.restore_default();
        assert_eq!(l.columns().iter().map(|c| c.key.as_ref()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert!(l.hidden.is_empty());
    }
}
