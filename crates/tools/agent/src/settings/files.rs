//! The list of what the user can write as files for the agent, with a switch for each: its skills, and its subagents.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::config::{self, Config};
use rustsuite_core::core::SuiteContext;
use rustsuite_ui::sections;
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected, table};
use rustsuite_ui::ui::{self, DialogKind, FormRow};

use super::{change, form};

pub struct File {
    pub name: String,
    pub from: &'static str,
    /// Its first line is in the table, the rest shows once it is selected.
    pub about: String,
}

/// What differs between the two.
#[derive(Clone, Copy)]
pub struct Kind {
    /// What one is called.
    pub word: &'static str,
    pub all: fn() -> Vec<File>,
    pub create: fn(&str) -> io::Result<PathBuf>,
    pub folder: fn() -> PathBuf,
    pub off: fn(&Config) -> &BTreeSet<String>,
    pub off_mut: fn(&mut Config) -> &mut BTreeSet<String>,
}

impl Kind {
    fn id(&self, part: &'static str) -> ElementId {
        (ElementId::from(self.word), part).into()
    }
}

pub struct Files {
    kind: Kind,
    found: Rc<RefCell<Vec<File>>>,
    table: Entity<TableState<Rows>>,
}

impl Files {
    pub fn new(kind: Kind, ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let found = Rc::new(RefCell::new(Vec::new()));
        let (count, cells, checked, changed) = (found.clone(), found.clone(), found.clone(), ctx.clone());
        let cell = move |file: &File, column: usize| match column {
            0 => Cell::Check(!(kind.off)(&config::get()).contains(&file.name)),
            1 => Cell::Text(file.name.clone()),
            2 => Cell::Text(file.from.into()),
            _ => Cell::Text(file.about.lines().next().unwrap_or_default().to_string()),
        };
        let table = Rows::new(
            &["On", "Name", "From", "Description"],
            &[40., 170., 90., 358.],
            move || count.borrow().len(),
            move |r, c| cells.borrow().get(r).map_or(Cell::Text(String::new()), |file| cell(file, c)),
        )
        .on_check(move |r, _, on, _, cx| {
            let Some(name) = checked.borrow().get(r).map(|file: &File| file.name.clone()) else { return };
            change(&changed, cx, |c| {
                let off = (kind.off_mut)(c);
                if on {
                    off.remove(&name);
                } else {
                    off.insert(name);
                }
            })
            .ok();
        })
        .into_state(window, cx);
        let mut files = Files { kind, found, table };
        files.reload(cx);
        files
    }

    pub fn reload(&mut self, cx: &mut Context<Self>) {
        let all = self.kind.all;
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async move { all() }).await;
            this.update(cx, |v, cx| {
                *v.found.borrow_mut() = found;
                reselect(&v.table, None, cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn create(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = cx.new(|cx| ui::field_state("", window, cx));
        let (field, me, kind) = (name.clone(), cx.entity().downgrade(), self.kind);
        form(
            &format!("New {}", kind.word),
            "Create",
            Rc::new(move |_, cx| ui::form(vec![FormRow::new("Name:", ui::field(&field).id(kind.id("name")))], cx).into_any_element()),
            Rc::new(move |_, cx| {
                let file = (kind.create)(name.read(cx).value().trim()).map_err(|e| format!("The {} could not be made: {e}", kind.word))?;
                cx.reveal_path(&file);
                me.update(cx, |v, cx| v.reload(cx)).ok();
                Ok(())
            }),
            window,
            cx,
        );
    }

    fn open_folder(&self, window: &mut Window, cx: &mut App) {
        let folder = (self.kind.folder)();
        match std::fs::create_dir_all(&folder) {
            Ok(()) => cx.open_with_system(&folder),
            Err(e) => ui::message_dialog(window, cx, DialogKind::Error, "Open folder", format!("{} could not be made: {e}", folder.display())),
        }
    }
}

impl Render for Files {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let kind = self.kind;
        let buttons = ui::same_size(
            vec![
                ui::button(kind.id("new"), &format!("New {}", kind.word)).on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.create(window, cx))),
                ui::button(kind.id("folder"), "Open folder").on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.open_folder(window, cx))),
                ui::button_tip(kind.id("reload"), "Reload", "Look through the folder again").on_click(cx.listener(|v, _: &ClickEvent, _, cx| v.reload(cx))),
            ],
            cx,
        );
        let about = selected(&self.table, cx).and_then(|r| Some(sections::text(&ui::truncate(&self.found.borrow().get(r)?.about, 2000))));
        div()
            .w_full()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .child(sections::beside_table(ui::button_column(buttons), table("files-table", &self.table, 660., ui::tall(260.))))
            .children(about)
    }
}
