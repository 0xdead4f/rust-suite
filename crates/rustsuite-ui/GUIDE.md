# rustsuite-ui: building tool UIs

`rustsuite-ui` (crate `rustsuite_ui`) is the Rust/GPUI port of RustSuite's `rustsuite.ui` package: the theme, the `Ui` helpers, the flat delegates, the glyphs and icons, and the small shared widgets. Build every tool UI from it so all tools look and behave alike.

- GPUI comes from `gpui-kit = "=0.12.0"`. `gpui_kit::*` is GPUI itself and `gpui_kit::component` is gpui-component 0.12.
- Every snippet in this guide compiles against the crate as shipped.
- GPUI-free helpers (`sentence`, `tip`, `truncate`, `NumberSorter`, `RowSelection`, `UiScale`, `Prefs`, `Unbuilt`) live in `rustsuite_core::ui`. The common ones are re-exported from `rustsuite_ui` and `rustsuite_ui::ui`.

## 1. Imports

```rust
use gpui_kit::*;                                   // Window, App, Context, Entity, div, px, ...
use gpui_kit::prelude::FluentBuilder as _;         // .when / .when_some / .map
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::select::SelectEvent;
use gpui_kit::component::table::{Column, DataTable, TableDelegate, TableEvent, TableState};
use rustsuite_ui::theme::{self, flat_table, palette};
use rustsuite_ui::ui::{self, BarPart, DialogKind, FormRow, Growth, OptionDialog, UiFont as _};
use rustsuite_ui::{bridge, glyphs};
```

Keep only the imports you use: the UI crates build with `-D warnings`.

## 2. Application and windows

```rust
fn main() {
    gpui_kit::application().with_assets(rustsuite_ui::Assets).run(|cx| {
        rustsuite_ui::init(cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(860.)), cx))),
            icon: rustsuite_ui::app_icon::window_icon(),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| MyTool::new(window, cx))).expect("open window");
        cx.activate(true);
    });
}
```

- `with_assets(rustsuite_ui::Assets)` is required. Every glyph is an SVG generated in memory and served by `Assets`, which falls back to gpui-kit's own icons. An app with its own `AssetSource` must ask `rustsuite_ui::Assets` first.
- Call `rustsuite_ui::init(cx)` once, before any window opens. It:
  - runs `gpui_kit::init`;
  - applies the saved theme;
  - installs the redrawn stock icons (sort marks, select arrow, menu tick);
  - starts the bridge's UI-thread queue.
- Open windows only with `gpui_kit::open_window`, never `cx.open_window`. It wraps the view in gpui-component's `Root`, which hosts dialogs, menus, popovers and tooltips.
- A tool inside the suite opens no window. It is an `Entity<V: Render>` that the shell puts in its tab: `.child(self.tool.clone())`.

## 3. Views and callbacks

A view is a struct implementing `Render`, created with `cx.new(|cx| V::new(window, cx))`. Create the stateful parts once in `new` and keep their entities: inputs, combos, tables, trees and child views. `render` rebuilds the cheap element tree every frame.

Almost every widget is controlled. The view owns the value and passes it in at render; the widget reports a change through a callback shaped `Fn(T, &mut Window, &mut App)` or `Fn(&mut Window, &mut App)`. `cx.listener` passes `&E`, so it does not fit those shapes. Use `ui::val(cx, |view, value, window, cx| ..)` and `ui::act(cx, |view, window, cx| ..)` instead: each updates the view and calls `cx.notify()`.

`FlatButton::on_click`, `IconButton::on_click` and `flat_table::th(..).on_click` take `Fn(&ClickEvent, &mut Window, &mut App)`. There, `cx.listener(|this, _: &ClickEvent, window, cx| ..)` works directly.

```rust
pub struct MyTool { host: Entity<InputState>, mode: Entity<ui::ComboState>, intercept: bool }

impl MyTool {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = cx.new(|cx| ui::field_state("example.com", window, cx));
        let mode = cx.new(|cx| ui::combo_state(["HTTP/1", "HTTP/2", "auto"], Some(0), window, cx));
        cx.subscribe(&host, |this, state, e: &InputEvent, cx| {
            if let InputEvent::PressEnter { .. } = e { /* state.read(cx).value() */ cx.notify(); }
        }).detach();
        cx.subscribe(&mode, |this, _, e: &SelectEvent<Vec<ui::ComboItem>>, cx| {
            if let SelectEvent::Confirm(Some(v)) = e { /* v: &SharedString */ cx.notify(); }
        }).detach();
        MyTool { host, mode, intercept: true }
    }
}

impl Render for MyTool {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette();
        div().size_full().flex().flex_col().bg(p.bg).text_color(p.text).plain_font()
            .child(ui::heading("Connection"))
            .child(ui::form(vec![
                FormRow::new("Host:", ui::field(&self.host)),
                FormRow::natural("HTTP mode:", ui::sized(ui::combo(&self.mode), 140.0, Growth::Chooser, cx)),
                FormRow::spanning(ui::check("intercept", "intercept requests", self.intercept)
                    .on_change(val(cx, |v: &mut Self, on: bool, _, _| v.intercept = on))),
            ], cx))
            .child(ui::primary_button("start", "Start", None)
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.start(window, cx))))
    }
}
```

Use `cx.subscribe_in(&entity, window, |this, e, ev, window, cx| ..)` when the handler needs the window. Element ids must be unique among stateful siblings. For repeated elements, use tuples such as `("row", ix)` or `(id.clone(), "close")`.

## 4. Theme: colours

`palette()` returns the active `&'static Palette`. Its fields are all `Hsla`:

- Page and surfaces: `bg` (the page), `content` (tables, editors, text areas), `surface`, `surface_2`, `surface_3`, `card`, `header`, `chrome`.
- Text and lines: `text`, `muted`, `disabled_text`, `icon`, `border` (hairlines), `error_red` (error text).
- Accent: `accent` (the rust red of the main action button and tab underlines), `accent_dark`, `accent_light` (selection tint), `accent_faint` (zebra stripe), `pill_bar` (the selected pill tab's bar).
- Controls: `control` (the blue of switched-on ticks, radios and segments), `control_tint`, `segment_off`, `toggle_off`, `tab_text`, `tab_text_on`, `field`, `field_border`, `field_bg`, `button_border`, `scroll_thumb`, `scroll_thumb_hover`.
- Status: `ok`, `highlight`.
- Code: `code_name`, `code_text`, `code_param`, `code_value`, `code_tag`, `code_comment`, `code_start`, `code_key`, `code_string`, `code_number`, `current_line`.
- Hex: `hex_offset`, `hex_ascii`.
- Diff: `diff_deleted`, `diff_added`, `diff_modified`.

Read `palette()` inside `render` and never store colours, because the theme switches live: `theme::choose(&ThemeChoice, cx)` (light, dark or a custom theme; it keeps the pref) and `theme::apply(dark, cx)` recolour and refresh every window.

Users can define their own themes (docs/themes.md): JSON files that set any of the palette's colours over a light or dark base. So:
- A colour that differs between themes belongs in the palette: add a line to `palette_table!` in `rustsuite-core/src/ui/custom_theme.rs` (key, field, light, dark, and a one-line doc), which gives the `Palette` field, the theme-file key and the docs table (re-generate it from the failing `custom_theme_test`). Do not pick one with `if is_dark() { .. } else { .. }`.
- A Java shade drawn next to a palette entry rather than from it (a grey a step off `BORDER`, the reference's own blue for a link) goes through `theme::shade(|p| p.border, hex(if is_dark() { 0x555555 } else { 0xDFDFDF }))`: the built-in themes keep the shade, and a custom theme that sets the entry gets its colour (at the shade's opacity). Name the use in that entry's doc line. Fixed colours stay only for meanings a theme must not change (danger and warning, white ink on `ACCENT`/`CONTROL`).
- Colours kept between frames go stale when the theme switches live. A `Glyph` follows by itself (its palette colours are repainted as the palette on show has them; white and black ink stays), and so do `TreeNode::color`, `RowTree::background` and `MessagePair::set_blank_background`. A colour of your own kept in a field is painted through `theme::recolour(c, made)` with the `&'static Palette` that was on show when it was taken; colours handed to a widget's state (text decorations, highlight styles, HTML with colours written in) are made again when `theme::switched(&mut self.painted)` says the palette changed (check it in `render`).
- `theme::is_dark()` is the base of the theme on show (a custom theme's included): use it only for the stock widgets' mode and for marks that must stay light or dark whatever the colours.
- Custom themes API: `Themes::{list, load, presets}`, `theme::{choice, problem, reload}`, `theme::ENTRIES` (key, field, `description()`, group), and `theme::hsla` to convert a theme colour.

Colour helpers:
- Theme: `theme::hex(0xRRGGBB)`, `theme::hexa(rgb, alpha)`, `theme::darker(c)`, `theme::shade(entry, java)`, `theme::recolour(c, made)`, `theme::switched(&mut made)`, `theme::RADIUS` (4.0).
- Shortcuts: `ui::grid()` (table lines), `ui::zebra()`, `ui::selection()`, `ui::error_red()`.

## 5. Fonts and measuring

There is one interface size, `ui::font_size()`, an `f32` in px:
- It is 11 by default (`theme::DEFAULT_FONT_SIZE`).
- `RUSTSUITE_FONT_SIZE` or the pref `ui.fontSize` overrides it, and `RUSTSUITE_SCALE` or `ui.scale` multiplies it.
- `ui::font_growth()` is the size minus 11, and `ui::font_height()` is the line height.

Never hard-code `text_size(px(13.))`. Use the `UiFont` faces on any `Styled` element: `.plain_font()`, `.bold_font()`, `.heading_font()` (bold, 2px larger) and `.mono_font(cx)`. The families are `theme::ui_font_family(cx)` and `theme::mono_font_family(cx)`.

Measuring:
- Measure text with `ui::text_width(text, ui::font_size(), bold, cx)` and `ui::mono_width(text, cx)`. These are shaped widths, like Java's `stringWidth`. Do not use gpui's `TextSystem::advance`, which under-measures.
- `ui::font_metrics(size, bold, cx)` returns `(ascent, descent)`, both positive.
- `ui::text_at(text, x, baseline, size, bold, color, cx)` places text absolutely on a baseline, for custom painting.

## 6. Sizes that follow the font

Java designed every dimension at 11px. Carry any number from the Java source through these helpers:
- `ui::tall(22.)` for control heights and `ui::roomy(25.)` for airy rows.
- `ui::wide(420.)` for widths that grow with the font.
- `ui::em(314.)` for widths in proportion to the font size.
- `ui::button_block(n) -> (w, h)` and `ui::column(at11, "widest text", bold, cx)`.
- `ui::sized(element, width_at11, Growth::Field | Growth::Chooser | Growth::Text { text, bold }, cx)` makes a control 22 high at 11px, with its width grown as Java's `Ui.sized` grows it. `ui::sized_width` returns just the number. `ui::sized_alike(width_at11, &texts, bold, cx)` gives several buttons one width.
- Field widths in columns: `ui::columns_width(ui::FIELD_COLUMNS /*24*/, cx)`.

## 7. Labels, text, tooltips

- `ui::heading("connection settings")`, `ui::label("Host:")` and `ui::bold(..)` return a `Div`. They sentence-case their text as `Ui.label` does: the first letter is raised and the rest kept. Pass the Java string verbatim.
- `ui::note(text, cx)` is a wrapping, read-only paragraph at most 90 columns wide.
- `ui::tip(text)` formats tooltip text as Java does. Also available: `ui::truncate(s, max)` and `ui::sentence(s)`.
- `.tooltip(ui::tooltip("text"))` gives any stateful element (`div().id(..)`) the themed tooltip.

## 8. Buttons

- `ui::button(id, "clear")` returns a sentence-cased `FlatButton`. Variants:
  - `ui::button_tip(id, text, tip)` adds a tooltip.
  - `ui::primary_button(id, "Start attack", Some(tip))` is filled with the accent; use at most one per panel.
- `FlatButton::new(id, label)` keeps the label verbatim.
  - Builders: `.primary(b)`, `.outlined(b)`, `.background(c)`, `.disabled(b)`, `.icon(glyph)`, `.tip(t)`, `.plain()`, `.on_click(|ev, window, cx| ..)`.
  - It is `Styled`, so `.w(px(..))` works.
  - It is a `DropdownMenu`: `.dropdown_menu(|m, w, cx| m.item(..))`.
- `ui::same_size(vec![..], cx)` gives buttons one width, at least `em(84)`. Lay them out with `ui::button_column(vec![..])`.
- Icon buttons:
  - `glyphs::button(id, glyphs::trash(16., p.icon), "Delete", |window, cx| ..)`, or `glyphs::IconButton::new(id, glyph).tip(..).on_click(..)`.
  - `glyphs::menu_button(id, "Table options", |menu, window, cx| menu.item(..))` is a kebab that opens a menu.
- `split_button::split_button(id, forward, "Forward").on_action(f).on_menu(|m, w, cx| m.item(..)).disabled(b)` is the back/forward button with a history menu.

## 9. Choices

- Ticks and radios:
  - `ui::check(id, "intercept requests", self.on).on_change(val(cx, |v, on: bool, _, _| v.on = on))`, with `.disabled(true)` when needed.
  - `ui::radio(id, "Off", self.mode == 0)` and `ui::switch_box(id, text, on)`.
- Switches: `small_switch::small_switch(id, on).on_toggle(..)`.
- Segments: `ui::segmented(id, &["Request", "Response"], self.sel, val(cx, |v, i: usize, _, _| v.sel = i))`.
- Combos:
  - Create the state with `cx.new(|cx| ui::combo_state(items, Some(i), window, cx))` and render it with `ui::combo(&state)`.
  - Read the value with `state.read(cx).selected_value()`, an `Option<&SharedString>`.
  - Hear changes through `SelectEvent::Confirm`, as in section 3.
- Layout pills: `layout_icons::create(id, on_choose)` and `layout_icons::create_dock_side(id, side, on_choose)`.

## 10. Fields and forms

- States, each made inside `cx.new(|cx| ..)`: `ui::field_state(text, window, cx)`, `ui::password_state(text, window, cx)` and `ui::search_state(window, cx)`.
- Elements:
  - `ui::field(&s)`.
  - `ui::short_field(&s, cx)`: a 64px number field.
  - `ui::search_field(&s)`: with the magnifier.
  - `ui::disabled_field(&s)`.
  - `ui::field_with(field, trailing)`: a field with a button at its right.
- Value and events:
  - Read the value with `s.read(cx).value()`, and set it with `s.update(cx, |s, cx| s.set_value("x", window, cx))`.
  - Events are `InputEvent::{Change, PressEnter { secondary, shift }, Focus, Blur}`.
- Multi-line text uses `gpui_kit::component::input::{Textarea, TextareaState}`:
  - Create the state with `TextareaState::new(window, cx).rows(6).default_value(text)`.
  - Render `Textarea::new(&st).appearance(false).mono_font(cx)` inside `div().border_1().border_color(ui::grid()).bg(p.content)`.

Forms put their labels in one measured column:

```rust
ui::form(vec![
    FormRow::new("Host:", ui::field(&self.host)),                 // control stretches
    FormRow::natural("Port:", ui::short_field(&self.port, cx)),   // control keeps its width
    FormRow::spanning(ui::check("tls", "use HTTPS", self.tls)),   // whole row, no label
    FormRow::element(ui::bold("Custom:"), anything),              // any label element
], cx)
```

- `ui::labelled(label, label_w, control, row_h)` builds one aligned row.
- `ui::section(id, "Title", Some("Explanation."), body)` is the collapsible section of side panels and options pages. It keeps its own fold state.

## 11. Layout, scrolling, panes

- Rows: `ui::row([..AnyElement])` sets parts 5px apart and `ui::vbox([..])` stacks them.
- Scrolling:
  - `ui::scroll_column(id, content)` is a vertical page scroller.
  - `ui::table_box(table)` is the framed holder for a table.
- Splits: `ui::split(id, Axis::Horizontal, 0.55, first, second)` is a resizable split whose weight is the first pane's share. Give the children `size_full()`, and nest splits for three panes.
- Filter bar:

```rust
ui::filter_bar(
    ui::filter_button("filter", "Filter: showing all items").on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.edit_filter(window, cx))),
    vec![BarPart::Field(ui::search_field(&self.search).into_any_element()),
         BarPart::Check(ui::check("scope", "in scope only", self.scope).into_any_element()),
         BarPart::Button(ui::button("clear", "Clear").into_any_element())],
)
```

- Side dock:
  - `side_dock::build(id, main, items, left, collapsed, "Settings", on_gear).width(300.)`, with items like `side_dock::Item::new("Inspector", pane_entity.clone(), Some(vertical_tab::inspector_mark()))`.
  - The pane's parts are `side_panel::header(id, title, side, on_side, on_close)` and `side_panel::gear(id, tip, f)`.
- Empty states: `empty_state::general(Some(art), gap, title, text, text_w, bg, buttons).footer(e, gap)`.
- First-run card: `tool_intro::ToolIntro::new("Repeater", about, tool_intro::volley(), 30., 300., on_close, on_never)`.
- Out-of-scope banner: `out_of_scope_banner::out_of_scope_banner(id, &ctx, window, cx)` returns an `Option<Div>`, so add it with `.children(..)`.

## 12. Tables

Tables are gpui-component's `DataTable`, styled through `flat_table`. Keep the columns in a `TableLayout` so the kebab's layout menu works:

```rust
struct Rows { items: Vec<Item>, layout: TableLayout, sort: flat_table::SortState, selected: Option<usize> }

impl Rows {
    fn new(cx: &App) -> Self {
        let cols = flat_table::distribute_widths(vec![
            flat_table::column("id", "#", true),          // true = first column (8px inset)
            flat_table::column("host", "host", false),    // titles are sentence-cased
            flat_table::column("status", "status", false),
        ], &[40., 220., 60.], cx);
        Rows { items: vec![], layout: TableLayout::new(cols), sort: flat_table::SortState::descending(0), selected: None }
    }
}

impl TableDelegate for Rows {
    fn columns_count(&self, _: &App) -> usize { self.layout.columns().len() }
    fn rows_count(&self, _: &App) -> usize { self.items.len() }
    fn column(&self, ix: usize, _: &App) -> Column { self.layout.columns()[ix].clone() }
    fn render_th(&mut self, ix: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> impl IntoElement {
        let name = self.layout.columns()[ix].name.clone();
        flat_table::th(("th", ix), name, self.sort.mark(ix)).on_click(cx.listener(move |t, _, _, cx| {
            let d = t.delegate_mut();
            d.sort.toggle(ix);
            /* sort d.items by d.sort.col / d.sort.ascending */
            cx.notify();
        }))
    }
    fn render_tr(&mut self, row: usize, _: &mut Window, cx: &mut Context<TableState<Self>>) -> Stateful<Div> {
        // The fill (selection, stripe) as its own layer: the table's hover shade would hide a `.bg()`.
        flat_table::tr(("row", row), row, (self.selected == Some(row)).then(ui::selection), cx)
    }
    fn render_td(&mut self, row: usize, col: usize, _: &mut Window, _: &mut Context<TableState<Self>>) -> impl IntoElement {
        let c = &self.layout.columns()[col];
        let it = &self.items[row];
        match c.key.as_ref() {
            "status" => div().plain_font().child(it.status.to_string()).into_any_element(),
            _ => div().plain_font().whitespace_nowrap().child(it.host.clone()).into_any_element(),
        }
    }
}
impl HasTableLayout for Rows { fn table_layout(&mut self) -> &mut TableLayout { &mut self.layout } }
impl flat_table::Selects for Rows { fn set_selected(&mut self, row: Option<usize>) { self.selected = row } }
```

In the view:
- Create: `let table = cx.new(|cx| TableState::new(Rows::new(cx), window, cx));`
- Select: `flat_table::follow_selection(&table, cx)` keeps `selected` as the table's (click, arrow keys, Escape). A table with a multi-row selection of its own is `row_selectable(false)` and passes its fill to `flat_table::tr` the same way.
- Render: `ui::table_box(flat_table::style(DataTable::new(&self.table)))`.
- Kebab: `glyphs::menu_button("kebab", "Table options", move |m, w, cx| table_layout_menu::build(m, &table, w, cx))`.
- New data: `table.update(cx, |t, cx| { t.delegate_mut().items = rows; t.refresh(cx); cx.notify(); })`.

Cells and sizing:
- Cells: `flat_table::tick(bool)`. Compare text that holds numbers with `rustsuite_ui::NumberSorter::natural(a, b)`.
- Widths: `distribute_widths`, `exact_widths` and `set_widths` match Java's `Ui.*Widths`.
- Heights: `flat_table::row_height()` and `header_height()`.
- To keep a selection across re-sorts, use `RowSelection<K>::changed(row, adjusting, |r| key_at(r))` and `current()`.

## 13. Trees

`RowTree` is an entity that emits `row_tree::SelectionChanged`:

```rust
let tree = cx.new(|cx| RowTree::new(cx).connectors(true)
    .context_menu(|id, menu, _, _| menu.item(PopupMenuItem::new(format!("Open {id}")))));
tree.update(cx, |t, cx| {
    t.set_roots(vec![TreeNode::new("h:example.com", "https://example.com").icon(site_icons::host(true, false))
        .children([TreeNode::new("h:example.com/a", "a").icon(site_icons::folder(false))])], cx);
    t.expand_all(cx);
});
cx.subscribe(&tree, |this, tree, _: &SelectionChanged, cx| { let ids = tree.read(cx).selection().to_vec(); cx.notify(); }).detach();
```

- Render it with `.child(self.tree.clone())`.
- Node ids must be unique and stable: expansion and selection survive `set_roots`.
- Options: `.single_selection()`, `.row_height(ui::tall(26.))`, `.indents(l, r)`, `.band(l, r)`, `.insets(t, l, b, r)`, `.background(c)` and `TreeNode::color(c)`.
- Methods: `expand`, `collapse`, `expand_all`, `selection`, `selected`, `is_selected`, `set_selection`, `select_row`, `clear_selection`, `node`, `visible`, `row_count`.

## 14. Tabs

- Flat tabs (the main tool bar, editor tabs):
  - `FlatTabs::new("tabs", vec![FlatTab::new("Proxy"), FlatTab::new("Repeater").icon(g)], self.tab).on_select(val(cx, |v, i: usize, _, _| v.tab = i))`.
  - Tab options: `.icon(g)`, `.divided(b)`.
  - The strip draws only the tabs; render the selected content yourself (`match self.tab`).
  - Import from `rustsuite_ui::theme::flat_tabbed_pane::{FlatTab, FlatTabs}`.
- Pill tabs (Intruder's Positions/Payloads): `pill_tabbed_pane::pill(id, w, selected, painted, content)`. The module also has `GAP` and `HEIGHT`.
- Closable numbered tabs (Repeater, Intruder): `tab_strip::wrap("strip", titles, sel).content(view).on_select(..).on_close(..).on_new(..).tab_menu(|i, m, w, cx| m.item(..), on_rename)`. The strip draws the "+" itself.
- Vertical strips: `vertical_tab::vertical_tab(id, "Payloads").mark(glyph).selected(b).on_click(f)`, with `vertical_tab::width()`.

## 15. Menus

All menus are gpui-component `PopupMenu`s, built in a closure `|menu, window, cx| -> PopupMenu`:

```rust
.dropdown_menu(|m, window, cx| m
    .item(PopupMenuItem::new("Copy URL").icon(glyphs::copy(14., palette().muted).icon()).on_click(|_, window, cx| { /* .. */ }))
    .item(PopupMenuItem::new("Wrap lines").checked(true))
    .item(PopupMenuItem::new("Delete").disabled(true))
    .separator()
    .submenu("Send to", window, cx, |m, _, _| m.item(PopupMenuItem::new("Repeater"))))
```

- Drop-down triggers: `FlatButton`, `IconButton`, `glyphs::menu_button`, and `ui::Trigger::new(id).child(..)` for any content.
- Right-click menus: `div().id("x").context_menu(|m, w, cx| ..)` (needs `ContextMenuExt`).
- Glyphs go into menus through `.icon()`.

## 16. Dialogs

Dialogs open inside the window. They are modal but do not block; answers arrive through callbacks.

- Message: `ui::message_dialog(window, cx, DialogKind::Info | Warning | Error | Question, "Title", "Line one\nLine two")`.
- Input: `ui::input_dialog(window, cx, "Rename tab", "Tab name:", |text, window, cx| ..)`. Enter chooses OK.
- Any buttons:

```rust
OptionDialog::new("Delete items").kind(DialogKind::Question).buttons(&["Cancel", "Delete"]).primary(1)
    .show(window, cx,
        |_, _| div().child("Delete the 3 selected items?").into_any_element(),
        move |answer: Option<usize>, window, cx| if answer == Some(1) { /* .. */ });
```

  An answer of `None` means the dialog was closed without a button. The default width is `.width(ui::em(420.))`.
- Notices: `NoticeDialog::new(notice_dialog::Kind::Info, "Project saved", text).list(Some("Saved:"), &["Proxy history"]).tick("Don't show this again").buttons(&["OK"]).primary(0).show(window, cx, |a, w, cx| ..)`.
  - `a.button` is an `Option<usize>`, `None` when the notice was dismissed.
  - `a.ticked` says whether the tick box was ticked.
- From a view:
  - Open with `cx.listener(|this, _: &ClickEvent, window, cx| ui::message_dialog(window, cx, ..))`.
  - The answer callback gets `&mut App`. To update the view, capture `cx.entity().downgrade()` and `.update(cx, ..)` it, or use `val` and `act`.
- Close a dialog from code with `window.close_dialog(cx)` (needs `gpui_kit::component::WindowExt as _`).

## 17. Icons and glyphs

A `Glyph` is a monochrome vector mark drawn to Java's geometry.
- It is an element: `.child(glyph)`.
- Methods: `.color(c)`, `.scale(k)`, `.width()`, `.height()`, and `.icon()` for a gpui-component `Icon`.

The library is `glyphs::NAME(size, colour)`, with `glyphs::SIZE` = 16. Names:
- kebab, help, gear, plus, plus_ring, pencil, copy, trash.
- chevron(.., dir, stroke), fold(c, up, stroke), sort_mark(c, asc), arrow(.., dir).
- save, scissors, clipboard, swap.
- funnel, search_left, search, tick, cross, hamburger, wrap, restore, clock, section.

Directions are 0 right, 1 down, 2 up, 3 left. `glyphs::trimmed(g)` and `glyphs::scaled(g)` adjust a glyph.

Icon sets:
- `tool_icons::{browser, console, search, info, gear}()`.
- `site_icons::{host(secure, muted), folder(muted), page(muted), parameters(muted)}`.
- `vertical_tab::{inspector_mark, notes_mark}()`.
- `theme::dialog_icon::dialog_icon(kind)` and `theme::check_icon::check_icon(round, on, enabled, rollover)`.
- `ui::switch_icon(on)`, `small_switch::picture(on)`, `empty_state::art_scaled(k)`, `tool_intro::{arrows, volley}()`.

App icon (the OS icon only; no window draws it): `window_icon()`, `images()` and `export(dir)`.

Your own glyph:

```rust
use rustsuite_ui::glyphs::{Cap, Glyph, Join};
let mark = Glyph::new("mytool-flag-16", 16., 16., p.text, |g| {
    g.stroke(1.3, Cap::Round, Join::Round);
    g.line(3., 2., 3., 14.).poly(&[(3., 2.), (13., 5.), (3., 8.)], true, false);
});
```

- The key must be unique across the suite and must name everything the drawing depends on.
- The colour is applied at paint time and is not part of the key.
- Pen methods: `stroke`, `dash`, `transform`, `line`, `poly(pts, close, fill)`, `path(d, bounds, fill)`, `ellipse`, `round_rect`, `rect`, `arc`.
- `.layer(key, colour, draw)` adds a second colour, and `.text(..)` adds a letter.

## 18. Core events on the UI thread

Core (`rustsuite-core`) raises events on its own threads, and GPUI state may only be touched on the UI thread. Use `rustsuite_ui::bridge`, the port of `SwingUtilities.invokeLater`:

```rust
// in MyView::new(window, cx)
let poster = bridge::connect(cx, |view: &mut MyView, added: Vec<Arc<Alert>>, cx| {
    view.alerts.extend(added);          // everything posted since the last batch, in order
    cx.notify();
});
suite.add_alert_listener(Arc::new(move |alert: &Arc<Alert>| { poster.post(alert.clone()); }));   // whatever listener API core offers
```

- `Poster<E>` is `Clone` and usable from any thread. `post` returns false once the view is gone; unregister the listener then.
- With no view at hand, use `bridge::invoke_later(|cx: &mut App| ..)`.
- Never block the UI thread on core calls. Either use `cx.spawn(async move |this, cx| { let r = cx.background_executor().spawn(async move { core_call() }).await; this.update(cx, |v, cx| { v.apply(r); cx.notify(); }).ok(); }).detach();`, or a std thread plus a `Poster`.

## 19. Settings and gotchas

- Preferences: `rustsuite_core::ui::Prefs::get(key)` and `Prefs::put(key, Some(v))` use a JSON file whose path `RUSTSUITE_SETTINGS` overrides. The theme preference is `ui.theme` (`light`, `dark` or `custom:<name>`, read by `ThemeChoice::preferred()`); `rustsuite_core::ui::dark_preferred()` says whether it is dark.
- Casing: `ui::label`, `heading`, `bold`, `button` and `flat_table::column` sentence-case their text; `FlatButton::new` and `PopupMenuItem` labels do not. Copy every user-visible string exactly from the Java source, except where it names Java as what RustSuite runs: there say what the port does, in the Java text's words (OpenSSL for TLS, hyper for HTTP/2).
- Element ids must be unique among siblings. A collision makes elements share hover, scroll or fold state.
- In `#[cfg(test)] mod tests`, do not write `use gpui_kit::*` or `use super::*`: GPUI's `test` attribute shadows `#[test]`. Import names one by one, and do not enable gpui `test-support`.
- On macOS, GPUI stops drawing covered windows and windows behind a locked screen.
- Gate every UI crate with `cargo clippy -p <crate> -- -D warnings`.

## 20. Known deviations of the UI foundation

- Java system properties became environment variables: rustsuite.theme is RUSTSUITE_THEME (dark|light|custom:<name>), rustsuite.fontSize is RUSTSUITE_FONT_SIZE, the UI scale is RUSTSUITE_SCALE, and the settings file is RUSTSUITE_SETTINGS. GPUI has no Java2D-style process scale, so the scale is folded into the interface font size. `UiScale::change_to` saves a new scale and starts the application again; the caller then closes the session and exits.
- Not ported, because GPUI has nothing to attach them to: JAVA_TOOL_OPTIONS and launcher handling, text-antialiasing hints, the macOS Command-key remapping of Swing input maps, and fitOptionWindows (dialogs size themselves).
- Dialogs are in-window gpui-component overlays hosted by Root. This covers OptionDialog (for JOptionPane), input and message dialogs and NoticeDialog. They are modal but do not block: answers go to callbacks instead of being returned. gpui-component's dialog shadow and minimum height are kept.
- The palette's two themes come from one table (theme::ENTRIES) instead of Theme.configure's two assignment branches. ThemePaletteTest checks the same invariants. The table adds ERROR_RED (Ui.ERROR_RED) and PILL_BAR (the pill tabs' bar), which Java picked by theme in code.
- Custom themes (docs/themes.md) are new: the pref ui.theme also takes custom:<name>, and a theme switches live instead of restarting the suite.
- AppIcon embeds its PNGs, so there is no generated fallback. GPUI honours WindowOptions.icon only on X11; macOS and Windows use the bundle icon.
- EmptyState.openDocs and Unbuilt.openProject use cx.open_url, which cannot report a browser that failed to open (Java showed a fallback message).
- gpui-component lacks these, so they are unsupported: table column auto-fit on header double-click, italic placeholder text, and platform scroll-step tuning.
- FlatSplitPaneUI's grab band is gpui-component's 4px handle rather than 3px.
- Table sorting: a header click calls SortState::toggle (ascending first, then reversed, as DefaultRowSorter.toggleSortOrder does), and the owner sorts its own rows.
- Ui.fontHeight is approximated as round(font size * 1.25) instead of FontMetrics.getHeight.
- Widgets are controlled: the caller owns checked, selected and text state and is told of changes, instead of Swing models and listeners.
- TabStrip draws its "+" new-tab button itself rather than keeping a fake last tab in the model, so the tab count is titles.len().
- VerticalTab's rotated label is an SVG <text> element in 'System Font', because GPUI cannot rotate text. Strip width and label length match Java.
- SideDock's latch, which collapses the pane when the view gets too narrow, is approximated.
- ToolIntro and NoticeDialog place text with font metrics and notice_dialog::wrap instead of Swing layout managers.
- SidePanel's close button is 27px wide.
- RowTree differences: - no horizontal scrolling - right-click selects the row before the menu opens - PageUp and PageDown move by a page - Ctrl+arrow (move the lead without selecting) is not supported - the hidden root is implicit: set_roots takes the top-level nodes
- TableLayoutMenu differences: - the layout lives in the table's delegate (HasTableLayout / TableLayout) - the default layout is the table's initial columns
- OutOfScopeBanner's scope and logging state is passed in by the owner; its dismissed flag is window-keyed state.
- A Java double-click quirk in the "Copied" feedback is not reproduced.
- Text widths are sums of cached per-character shaped widths, so kerning is ignored.
- Java tests became Rust integration tests in rustsuite-ui/tests and rustsuite-core/tests. Assertions that need a live App context were checked visually instead (see open issues).

## 21. Tools and the shell

A tool is two halves joined by an `Arc`.

- The core half, `rustsuite_core::core::ToolModule`: `Send + Sync`, `&self` methods, called on any thread.
  - `name()`: lower case, as the tab and "Send to" menus show it.
  - `init(&ctx)`: register sinks and listeners. It runs once every tool is entered in the context, on the UI thread. Closures registered here outlive the `&self` it gets: keep a `Weak<Self>` made with `Arc::new_cyclic` (below), or the state in an inner `Arc`.
  - `save_state()` runs on the autosave and backup threads while the UI is in use, and `restore_state(v)` may run on any thread. Both take a `serde_json::Value` (add `serde_json = "1"`). So everything a project saves lives here, behind `Mutex`es: mirror an editor's text here on `InputEvent::Change`, never read a view to save it.
  - `shutdown()`.
- The UI half, `rustsuite_ui::ToolUi`, on the UI thread only (it is not `Send`):
  - `module()`: the core half, the same `Arc` on every call.
  - `tabs(&mut self, window, cx)`: asked once, after every tool's `init`, with the main window. One tab means no inner tab bar, unless `always_tabbed()` says true. Keep in `self` the views `menus` needs, and register Settings panes here: it is the first call with `cx`.
  - `menus()`: `Menu::new(title, builder)` for the menu bar. Asked after `tabs` and again whenever the shell rebuilds the bar, so keep it cheap. The builder runs each time the menu opens, so it can list what is there now (Repeater's and Intruder's tabs).
- Views draw from the core half. The core half keeps a `Poster` per view (`Mutex<Vec<Poster<E>>>`) and posts after a change, from any thread, forgetting posters whose view has gone: `views.retain(|v| v.post(e))`.
  - `bridge::connect(cx, apply)` makes a view's poster.
  - `bridge::connect_in(window, cx, apply)` is for a batch that needs the window: to set an editor's text, make an `InputState` (a sink that opens a Repeater tab), focus, or open a dialog.

Rules that keep tools from deadlocking or panicking:

- A sink runs on the sender's thread, which is the UI thread when the user picks "Send to" from a menu. A listener runs on the thread that raised the event. In either, never block or wait for the UI thread: change the core half and post, or use `bridge::invoke_later`.
- Hold no lock of your own while you call out: into the context (`send_to` runs the sink at once, on this thread), into another tool, or into a poster's view. Lock, copy or change, unlock, then call.
- Never block the UI thread on core work (section 18).
- Reading or updating an entity while it is being updated panics. Menu builders, Settings pane builders and `bridge` batches may read a tool's views. Code that runs inside a view's own update must use `self`, not that view's `Entity`.
- `shell::*` and `settings_dialog::open` calls work from anywhere on the UI thread, any handler included: they act once the current update is over, before the next frame. So `shell::selected_tool(cx)` right after `shell::select_tool(..)` still gives the old tool.
- Before the app installs its shell and Settings window, `shell` calls and opening Settings do nothing (`selected_tool` gives "", `main_window` gives `None`). Registering panes works at any time.

The constructor, so the app can wire every tool alike:

- A tool crate exports `pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi>`.

The whole tool:

```rust
use std::sync::{Arc, Mutex, Weak};

use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::*;
use rustsuite_core::core::{HttpMessage, HttpService, SuiteContext, ToolModule};
use rustsuite_ui::bridge::{self, Poster};
use rustsuite_ui::theme::palette;
use rustsuite_ui::tool::{Menu, Tab, ToolUi};
use rustsuite_ui::ui::{self, DialogKind, UiFont as _};
use rustsuite_ui::{about_dialog, settings_dialog, shell, windows};
use serde_json::Value;

/// The constructor every tool crate exports, for the app's bootstrap.
pub fn tool(ctx: &Arc<SuiteContext>) -> Box<dyn ToolUi> {
    Box::new(NotesTool { notes: Notes::new(), ctx: ctx.clone(), view: None })
}

/// The core half: `Send + Sync`, called on any thread. Everything saved lives here.
pub struct Notes {
    /// For the closures `init` registers, which outlive the `&self` it is given.
    me: Weak<Notes>,
    text: Mutex<String>,
    /// One per view, so a change made on any thread redraws them all.
    views: Mutex<Vec<Poster<()>>>,
}

impl Notes {
    fn new() -> Arc<Self> {
        Arc::new_cyclic(|me| Notes { me: me.clone(), text: Mutex::default(), views: Mutex::default() })
    }

    fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }

    fn set(&self, text: String) {
        *self.text.lock().unwrap() = text;
        self.changed();
    }

    fn append(&self, line: &str) {
        self.text.lock().unwrap().push_str(line);
        self.changed();
    }

    /// Tell every view, forgetting those that have gone. Called with no other lock held.
    fn changed(&self) {
        self.views.lock().unwrap().retain(|view| view.post(()));
    }
}

impl ToolModule for Notes {
    fn name(&self) -> String {
        "notes".into()
    }

    fn init(&self, ctx: &Arc<SuiteContext>) {
        // "Send to notes" runs on the sender's thread, which may be the UI thread: never block.
        let me = self.me.clone();
        let sink = move |_: Option<&HttpService>, req: Option<&HttpMessage>, _: Option<&HttpMessage>, _: Option<&str>| {
            let (me, sent) = (me.clone(), req.map(|r| r.to_string()).unwrap_or_default());
            // The tool on screen is the shell's to say, on the UI thread.
            bridge::invoke_later(move |cx| {
                if let (Some(notes), Some(line)) = (me.upgrade(), sent.lines().next()) {
                    notes.append(&format!("{line} (from {}). ", shell::selected_tool(cx)));
                }
            });
        };
        ctx.register_sink("notes", Arc::new(sink));
    }

    fn save_state(&self) -> Option<Value> {
        Some(Value::String(self.text()))
    }

    fn restore_state(&self, state: Value) {
        if let Value::String(text) = state {
            self.set(text);
        }
    }
}

/// The UI half: on the UI thread only.
pub struct NotesTool {
    notes: Arc<Notes>,
    ctx: Arc<SuiteContext>,
    /// Made by `tabs`, kept for `menus`.
    view: Option<Entity<NotesView>>,
}

impl ToolUi for NotesTool {
    fn module(&self) -> Arc<dyn ToolModule> {
        self.notes.clone()
    }

    fn tabs(&mut self, window: &mut Window, cx: &mut App) -> Vec<Tab> {
        // A fresh page each time a Settings window shows it, from what core holds.
        let notes = self.notes.clone();
        settings_dialog::register(
            "Notes",
            move |_, cx| {
                let text = SharedString::from(format!("The notes hold {} characters.", notes.text().len()));
                cx.new(|_| Text(text)).into()
            },
            cx,
        );
        let notes = self.notes.clone();
        let view = cx.new(|cx| NotesView::new(notes, window, cx));
        self.view = Some(view.clone());
        vec![Tab::new("notes", view), settings_dialog::launcher("Notes settings", "Notes", cx)]
    }

    fn menus(&self) -> Vec<Menu> {
        let (notes, ctx, view) = (self.notes.clone(), self.ctx.clone(), self.view.clone());
        vec![Menu::new("notes", move |m, _, cx| {
            // Built each time the menu opens, from what is there now.
            let empty = view.as_ref().is_none_or(|v| v.read(cx).field.read(cx).value().is_empty());
            let (notes, ctx) = (notes.clone(), ctx.clone());
            m.item(PopupMenuItem::new("Clear").disabled(empty).on_click(move |_, _, _| notes.set(String::new())))
                .item(PopupMenuItem::new("Send a request from another thread").on_click(move |_, _, _| {
                    let (ctx, req) = (ctx.clone(), HttpMessage::new(b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n".to_vec()));
                    std::thread::spawn(move || {
                        ctx.send_to("notes", None, Some(&req), None, None);
                        ctx.send_to("notes window", None, Some(&req), None, None);
                    });
                }))
                .item(PopupMenuItem::new("Say hello from another thread").on_click(|_, _, _| {
                    std::thread::spawn(|| {
                        // No window at hand: the dialog goes over the main window (`ctx.frame()`).
                        bridge::invoke_later(|cx| {
                            shell::with_main_window(cx, |window, cx| ui::message_dialog(window, cx, DialogKind::Info, "Notes", "Hello from another thread."));
                        });
                    });
                }))
                .item(PopupMenuItem::new("Go to the proxy").on_click(|_, _, cx| shell::select_tool("proxy", cx)))
        })]
    }
}

/// The page. Its text is the core half's: each edit goes there, so `save_state`, on the
/// autosave thread, never needs the view.
struct NotesView {
    notes: Arc<Notes>,
    field: Entity<InputState>,
}

impl NotesView {
    fn new(notes: Arc<Notes>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| ui::field_state(&notes.text(), window, cx));
        let core = notes.clone();
        cx.subscribe(&field, move |_, field, e: &InputEvent, cx| {
            if let InputEvent::Change = e {
                core.set(field.read(cx).value().to_string());
            }
        })
        .detach();
        // A change made elsewhere: setting a field's text needs the window, hence `connect_in`.
        let poster = bridge::connect_in(window, cx, |view: &mut Self, _: Vec<()>, window, cx| {
            let text = view.notes.text();
            if view.field.read(cx).value().as_ref() != text.as_str() {
                view.field.update(cx, |field, cx| field.set_value(text, window, cx));
            }
            cx.notify();
        });
        notes.views.lock().unwrap().push(poster);
        NotesView { notes, field }
    }
}

impl Render for NotesView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let (add, open) = (self.notes.clone(), self.notes.clone());
        let buttons = div()
            .flex()
            .gap(px(6.))
            .child(ui::button("add", "Add a line").on_click(move |_, _, _| add.append("A line. ")))
            .child(ui::button("window", "Open in a window").on_click(move |_, window, cx| {
                // A handler has its window: the new one is placed by it.
                let text: SharedString = open.text().into();
                windows::open("Notes", size(px(600.), px(400.)), Some(window), cx, |_, cx| cx.new(|_| Text(text))).ok();
            }))
            .child(ui::button("settings", "Notes settings").on_click(|_, window, cx| settings_dialog::open(Some(window), Some("Notes"), cx)))
            .child(ui::button("proxy", "Go to the proxy").on_click(|_, _, cx| shell::select_tool("proxy", cx)))
            .child(ui::button("about", "About").on_click(|_, window, cx| about_dialog::show(window, cx)));
        div().size_full().flex().flex_col().gap(px(12.)).p(px(16.)).child(buttons).child(ui::field(&self.field))
    }
}

/// Text as a view.
struct Text(SharedString);

impl Render for Text {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(16.)).bg(palette().bg).text_color(palette().text).plain_font().child(self.0.clone())
    }
}
```

What Java reached through `ctx.frame()`, `SuiteFrame` and `Frame.getFrames()`:

| Java | Rust |
|---|---|
| `sf.selectTool("target")` | `shell::select_tool("target", cx)`: the exact name; an unknown one does nothing |
| `sf.selectedTool()` | `shell::selected_tool(cx)`, "" when none. In a sink, read it inside `bridge::invoke_later` |
| `sf.launchBrowserPublic()` | `shell::launch_browser(cx)` |
| `ctx.frame()` or `getWindowAncestor(this)` as a dialog's parent, in a handler | the handler's `window` |
| `ctx.frame()` with no window at hand (a sink, a listener, a `connect` batch) | `shell::with_main_window(cx, \|window, cx\| ui::message_dialog(window, cx, ..))` |
| `ctx.frame().toFront()` | `shell::with_main_window(cx, \|window, _\| window.activate_window())` |
| `SwingUtilities.invokeLater(..)` | `bridge::invoke_later(\|cx\| ..)` |
| `SettingsDialog.register("Proxy", () -> pane)` | `settings_dialog::register("Proxy", \|window, cx\| ..into(), cx)` in `tabs` (Java: `init` or `tabs`) |
| `SettingsDialog.open(owner, ctx, "Tools > Proxy")` | `settings_dialog::open(Some(window), Some("Tools > Proxy"), cx)`: a legacy category or a page path |
| `new Tab("Proxy settings", SettingsDialog.launcher(ctx, "Proxy", ..))` | `settings_dialog::launcher("Proxy settings", "Proxy", cx)` |
| `new SearchWindow(ctx).setVisible(true)` with `setLocationRelativeTo(ctx.frame())` | `windows::open("Search", size(px(1000.), px(700.)), Some(window), cx, \|window, cx\| cx.new(\|cx\| SearchWindow::new(window, cx)))` |
| `setIconImages(ctx.frame().getIconImages())` | `windows::open` does it |
| `AboutDialog.show(frame)`, `AboutDialog.open(url)` | `about_dialog::show(window, cx)`, `cx.open_url(url)` |
| `isShowing()`, a hierarchy or `componentShown` listener | `render` runs only while the view is on screen |

A Settings pane builder runs each time a newly opened Settings window first shows its page, in that window. Build a fresh view there from what core holds (`ctx.settings()`, the core half), not a view kept from `tabs`: its subscriptions belong to the main window. A Java pane that `extends SettingsPage` returns the `SettingsPage` port's entity itself, not a view around it, so "Restore defaults" finds it.

Windows of a tool's own (`windows::open`):

- They get the title, the suite's icon, and the place `setLocationRelativeTo(owner)` gives: centred on the owner, beside it when that runs off the bottom of the screen, and kept on screen.
- Pass the handler's `window` as `near`. `None` goes by the main window, which suits code with no window at hand (`bridge::invoke_later`). From the main window's own handlers pass `Some(window)`: the main window cannot be read while it is being updated, and with `None` the new window is centred on the screen.
- `windows::options(..)` returns the `WindowOptions`, for a window that needs more (a minimum size).
- `open` returns `Result<(AnyWindowHandle, Entity<V>)>`. Keep the handle to raise the window again (`window.activate_window()`) instead of opening a second.

For the app, which writes the shell:

- Start as `Bootstrap.registerTools` and `SuiteFrame.buildUi` do:
  1. `ctx.register_tool(t.module())` for every tool, in tab order: target, proxy, intruder, repeater.
  2. `t.module().init(&ctx)` for every tool.
  3. `shell::install(..)`, then `tabs` for every tool inside the main window, then the menu bar.
- Implement `shell::Shell` on a handle to the main window, and `shell::install(Rc::new(handle), cx)`.
  - Its methods are called once the current update is over, so they may update the main window and the shell's entities.
  - `selected_tool` may be asked while the shell's entities are being updated: keep the name where it can always be read, an `Rc<RefCell<String>>` in the handle.
- Implement `settings_dialog::SettingsWindow` and call `settings_dialog::install`.
  - `open(near, category, cx)` is called once the current update is over, with the owner as an `AnyWindowHandle`: read it with `near.update(cx, |_, w, cx| windows::options(.., Some(w), cx))`. With no category a new window opens at "Tools > Proxy"; an open window is un-minimised, raised, and moved to the category when one is given.
  - Build a page's pane with `settings_dialog::registered(category, cx)` when the page is first shown in that window.
  - `restore_defaults` says how many pages it restored over the main window (`shell::with_main_window`), whichever window the menu is in. `load` and `save` put their dialogs over the `window` they are given.
- In the menu bar, the menu builder calls `settings_dialog::user_settings_menu(menu, window, cx)` and `project_settings_menu(..)`, each of which adds its submenu. Tool menus follow, with `shown_title(&menu.title)`.
- On an inner strip, draw each tab with `settings_dialog::strip_tab(&tab)`. On a choice, `if !settings_dialog::launch(&tabs[i], window, cx) { selected = i }`.

Deviations from Java:

- `ToolUi` is the UI half of `ToolModule`: `tabs`, `menus` and `always_tabbed` sit beside the core trait, not in it. `tabs` takes `&mut self` so a tool can keep what it made.
- The shell and `SettingsDialog.open` calls take effect once the current update is over, not at once.
- A launcher tab has no heading or note. Java's were never seen.
- `SettingsDialog`'s window is installed behind `SettingsWindow`. Until it is, opening Settings and the menus' items do nothing.
- `windows::open` sizes are content sizes, so a window is a title bar taller than Java's frame of the same size. Secondary windows keep the platform title bar; the merged `TitleBar` is not ported.
- The About box's "Java" row is "Rust" (the compiler, recorded by `build.rs`). "System" is `sysinfo`'s long OS version and the architecture: "macOS 15.6.1 Sequoia (aarch64)".

Test a view headless: with `rustsuite-ui = { path = "../../rustsuite-ui", features = ["test-support"] }`
in a crate's dev-dependencies, `#[gpui_kit::test]` tests open views with `rustsuite_ui::testing::open`
and use `gpui_kit::test::TestWindowExt` to render, find elements by id, read their bounds, value,
focus and text, click and type. `crates/rustsuite-ui/tests/field_uniformity_test.rs` is an example.
