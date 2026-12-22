//! Settings > AI Agent > Models: what a new chat starts with, and the providers that can answer it.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectItem, SelectState};
use gpui_kit::component::table::TableState;
use gpui_kit::*;
use rustsuite_core::agent::config::{self, Config, DEFAULT_MODEL, Effort, Format, ProviderSettings};
use rustsuite_core::agent::model::{self, Key, Provider, key_file};
use rustsuite_core::agent::{secret, set_secret};
use rustsuite_core::core::SuiteContext;
use rustsuite_ui::options_page::{Part, build, field_row};
use rustsuite_ui::sections;
use rustsuite_ui::settings::rows_table::{Cell, Rows, reselect, selected, table};
use rustsuite_ui::settings::settings_page::{Kind, SettingsPage};
use rustsuite_ui::ui::{self, ComboItem, ComboState, DialogKind, FormRow};

use super::{area, change, confirm_removal, form, lines, on_typed, told, web_address};
use crate::Agent;

const MODEL: &str = "What a new chat starts with. The effort is how long a model thinks before it answers.";
const PROVIDERS: &str = "What the agent reads, recorded traffic included, is sent to the provider of the model you choose. A local provider, \
    such as Ollama or llama.cpp, keeps it on this computer. Anthropic also works without a key once you have run \"ant auth login\".";
const MODELS_OWN: &str = "Model's own";
const EFFORTS: [Effort; 5] = [Effort::Low, Effort::Medium, Effort::High, Effort::XHigh, Effort::Max];
/// In the order of the form's list.
const FORMATS: [(Format, &str); 2] = [(Format::OpenAi, "OpenAI-compatible"), (Format::Anthropic, "Anthropic-compatible")];

pub fn page(agent: &Arc<Agent>, window: &mut Window, cx: &mut App) -> Entity<SettingsPage> {
    let ctx = agent.ctx.clone();
    let view = cx.new(|cx| Models::new(&ctx, window, cx));
    let (model, effort) = (view.read(cx).model.clone(), view.read(cx).effort.clone());

    let tokens = || config::get().max_tokens.map(|n| n.to_string()).unwrap_or_default();
    let longest = number(&tokens(), MODELS_OWN, window, cx);
    let saving = ctx.clone();
    on_typed(&longest, window, cx, move |text, cx| {
        let typed = text.parse().ok().filter(|n| *n > 0);
        if (typed.is_some() || text.is_empty()) && typed != config::get().max_tokens {
            change(&saving, cx, |c| c.max_tokens = typed).ok();
        }
        tokens()
    });
    let steps = number(&config::get().max_steps.to_string(), "", window, cx);
    let saving = ctx.clone();
    on_typed(&steps, window, cx, move |text, cx| {
        let typed = if text.is_empty() { Some(Config::default().max_steps) } else { text.parse().ok().filter(|n| *n > 0) };
        if let Some(n) = typed.filter(|n| *n != config::get().max_steps) {
            change(&saving, cx, |c| c.max_steps = n).ok();
        }
        config::get().max_steps.to_string()
    });

    let restore: ui::Callback = Rc::new(move |_, cx| {
        let Config { model, effort, max_tokens, max_steps, .. } = Config::default();
        change(&ctx, cx, |c| (c.model, c.effort, c.max_tokens, c.max_steps) = (model, effort, max_tokens, max_steps)).ok();
    });
    let field = |field: Entity<InputState>, id: &'static str| {
        build(move |_, cx| div().on_mouse_down_out(ui::end_typing(&field)).child(ui::short_field(&field, cx).id(id).w(px(ui::wide(90.)))))
    };
    cx.new(|_| {
        let mut page = SettingsPage::new("agent-models");
        page.block(
            "Model",
            Kind::User,
            Some(MODEL),
            Some(restore),
            vec![
                field_row("Default model:", build(move |_, _| ui::combo(&model).id("agent-model").search_placeholder("Search").w(px(ui::wide(360.)))), None),
                field_row("Effort:", build(move |_, _| ui::combo(&effort).id("agent-effort").w(px(ui::wide(120.)))), None),
                field_row("Longest answer:", field(longest, "agent-longest"), Some("tokens")),
                field_row("Steps per question:", field(steps, "agent-steps"), Some("before the agent stops and waits for you")),
            ],
        );
        page.block("Providers", Kind::User, Some(PROVIDERS), None, vec![Part::with(move |_, _| div().w_full().child(view.clone()))]);
        page
    })
}

pub(super) fn number(value: &str, blank: &'static str, window: &mut Window, cx: &mut App) -> Entity<InputState> {
    cx.new(|cx| ui::field_state(value, window, cx).placeholder(blank).validate(|t, _| t.bytes().all(|b| b.is_ascii_digit())))
}

/// A model in the list of all of them.
#[derive(Clone)]
pub(super) struct Choice {
    pub reference: SharedString,
    pub title: SharedString,
}

impl SelectItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &SharedString {
        &self.reference
    }

    /// Every word, in the name or the id.
    fn matches(&self, query: &str) -> bool {
        let text = format!("{} {}", self.title, self.reference).to_lowercase();
        query.to_lowercase().split_whitespace().all(|word| text.contains(word))
    }
}

/// The models of the providers that are ready, and `now`, the one that is set, whatever its provider lacks.
pub(super) fn choices(providers: &[Provider], now: Option<&str>) -> Vec<Choice> {
    let ready = providers.iter().filter(|p| p.key() != Key::Missing);
    let mut all: Vec<Choice> =
        ready.flat_map(|p| model::models(p).into_iter().map(|m| Choice { reference: m.reference.into(), title: format!("{}: {}", p.name, m.name).into() })).collect();
    if let Some(now) = now
        && !all.iter().any(|c| c.reference.as_str() == now)
    {
        all.insert(0, Choice { reference: now.to_string().into(), title: format!("{} (not offered now)", model::name(now)).into() });
    }
    all
}

fn key_status(p: &Provider) -> String {
    match p.key() {
        Key::Saved => "Saved".into(),
        Key::Env(name) => format!("From {name}"),
        Key::SignIn => "None saved, uses \"ant auth login\"".into(),
        Key::NotNeeded if !p.custom => "Not needed".into(),
        Key::Missing | Key::NotNeeded => "None".into(),
    }
}

struct Models {
    ctx: Arc<SuiteContext>,
    model: Entity<SelectState<SearchableVec<Choice>>>,
    effort: Entity<ComboState>,
    /// With what to say of their keys.
    providers: Rc<RefCell<Vec<(Provider, String)>>>,
    table: Entity<TableState<Rows>>,
    /// The name of the provider being asked something.
    asking: Option<String>,
}

impl Models {
    fn new(ctx: &Arc<SuiteContext>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = cx.new(|cx| SelectState::new(SearchableVec::new(Vec::new()), None, window, cx).searchable(true));
        cx.subscribe_in(&model, window, |v, _, e: &SelectEvent<SearchableVec<Choice>>, window, cx| {
            if let SelectEvent::Confirm(Some(reference)) = e {
                change(&v.ctx, cx, |c| c.model = reference.to_string()).ok();
                v.show_chosen(window, cx);
            }
        })
        .detach();
        let names = std::iter::once(MODELS_OWN).chain(EFFORTS.iter().map(Effort::as_str));
        let effort = cx.new(|cx| ui::combo_state(names, None, window, cx));
        cx.subscribe_in(&effort, window, |v, _, e: &SelectEvent<Vec<ComboItem>>, window, cx| {
            if let SelectEvent::Confirm(Some(word)) = e {
                change(&v.ctx, cx, |c| c.effort = EFFORTS.into_iter().find(|e| e.as_str() == word.as_str())).ok();
                v.show_chosen(window, cx);
            }
        })
        .detach();

        let providers = Rc::new(RefCell::new(Vec::new()));
        let (count, cells, me) = (providers.clone(), providers.clone(), cx.entity().downgrade());
        let table = Rows::new(
            &["Provider", "API key", "Address"],
            &[150., 210., 290.],
            move || count.borrow().len(),
            move |r, c| {
                Cell::Text(cells.borrow().get(r).map_or(String::new(), |(p, key): &(Provider, String)| match c {
                    0 => p.name.clone(),
                    1 => key.clone(),
                    _ => p.base_url.clone(),
                }))
            },
        )
        .on_open(move |_, window, cx| {
            me.update(cx, |v, cx| v.edit_selected(window, cx)).ok();
        })
        .into_state(window, cx);
        let mut models = Models { ctx: ctx.clone(), model, effort, providers, table, asking: None };
        models.reload(window, cx);
        models
    }

    /// Show the providers as they are now, and what they offer.
    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let found = model::providers();
        let choices = choices(&found, Some(&config::get().model));
        let with_key = |p: Provider| {
            let key = key_status(&p);
            (p, key)
        };
        *self.providers.borrow_mut() = found.into_iter().map(with_key).collect();
        self.model.update(cx, |m, cx| m.set_items(SearchableVec::new(choices), window, cx));
        self.show_chosen(window, cx);
        cx.notify();
    }

    fn show_chosen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let config = config::get();
        self.model.update(cx, |m, cx| m.set_selected_value(&config.model.clone().into(), window, cx));
        let effort = config.effort.map_or(MODELS_OWN, |e| e.as_str());
        self.effort.update(cx, |e, cx| e.set_selected_value(&effort.into(), window, cx));
    }

    /// The id and name of the selected provider, and whether the user added it.
    fn selected(&self, cx: &App) -> Option<(String, String, bool)> {
        let row = selected(&self.table, cx)?;
        self.providers.borrow().get(row).map(|(p, _)| (p.id.clone(), p.name.clone(), p.custom))
    }

    fn edit_selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((id, ..)) = self.selected(cx) {
            self.edit(&id, &[], window, cx);
        }
    }

    /// `found` are models to add to those listed for it.
    fn edit(&mut self, id: &str, found: &[String], window: &mut Window, cx: &mut Context<Self>) {
        let form = {
            let providers = self.providers.borrow();
            let Some((provider, _)) = providers.iter().find(|(p, _)| p.id == id) else { return };
            Form::new(Some(provider), found, window, cx)
        };
        self.show(form, window, cx);
    }

    fn show(&mut self, fields: Form, window: &mut Window, cx: &mut Context<Self>) {
        let (fields, me) = (Rc::new(fields), cx.entity().downgrade());
        let drawn = fields.clone();
        form(
            if fields.id.is_some() { "Edit provider" } else { "Add provider" },
            "Save",
            Rc::new(move |_, cx| drawn.draw(cx)),
            Rc::new(move |window, cx| me.update(cx, |v, cx| v.save(&fields, window, cx)).unwrap_or(Ok(()))),
            window,
            cx,
        );
    }

    fn save(&mut self, form: &Form, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let text = |field: &Entity<InputState>| field.read(cx).value().trim().to_string();
        let (name, key) = (text(&form.name), text(&form.key));
        let url = text(&form.url).trim_end_matches('/').to_string();
        let models = lines(&form.models.read(cx).value());
        if form.custom && name.is_empty() {
            return Err("Give the provider a name.".into());
        }
        if form.custom || !url.is_empty() {
            web_address(&url)?;
        }
        let format = form.format.read(cx).selected_value().and_then(|v| FORMATS.iter().find(|(_, name)| *name == v.as_str())).map(|(format, _)| *format);
        let id = form.id.clone().unwrap_or_else(|| free_id(&name));

        let file = key_file(&id);
        let old = secret(&file).unwrap_or_default();
        if key != old {
            told(&self.ctx, "The API key could not be saved", set_secret(&file, &key))?;
        }
        let saved = change(&self.ctx, cx, |c| {
            let mut settings = ProviderSettings { base_url: Some(url).filter(|u| !u.is_empty()), models, ..Default::default() };
            if form.custom {
                (settings.name, settings.format) = (Some(name), format.or(Some(Format::OpenAi)));
            }
            if settings == ProviderSettings::default() {
                c.providers.remove(&id);
            } else {
                c.providers.insert(id.clone(), settings);
            }
        });
        // A key must not stay behind for a provider that was not saved, nor go to the address it had.
        if saved.is_err() && key != old {
            told(&self.ctx, "The API key could not be put back", set_secret(&file, &old)).ok();
        }
        saved?;
        self.reload(window, cx);
        let row = self.providers.borrow().iter().position(|(p, _)| p.id == id);
        reselect(&self.table, row, cx);
        Ok(())
    }

    fn remove(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name, true)) = self.selected(cx) else { return };
        let me = cx.entity().downgrade();
        confirm_removal(format!("Remove {name} and its API key?"), window, cx, move |window, cx| {
            me.update(cx, |v, cx| {
                // The key first: one left behind would go to whatever is next added under this id.
                let gone = told(&v.ctx, "The API key could not be deleted", set_secret(&key_file(&id), ""));
                let gone = gone.and_then(|()| {
                    change(&v.ctx, cx, |c| {
                        c.providers.remove(&id);
                        let gone = |model: &str| model.split_once('/').is_some_and(|(provider, _)| provider == id);
                        if gone(&c.model) {
                            c.model = DEFAULT_MODEL.into();
                        }
                        c.subagent_model.take_if(|model| gone(model));
                    })
                });
                if gone.is_ok() {
                    reselect(&v.table, None, cx);
                }
                v.reload(window, cx);
            })
            .ok();
        });
    }

    /// Ask the selected provider what models it has: to add them, or only to see whether it answers.
    fn ask(&mut self, add: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name, _)) = self.selected(cx).filter(|_| self.asking.is_none()) else { return };
        self.asking = Some(name.clone());
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let asked = id.clone();
            let answer = cx.background_executor().spawn(async move { model::fetch(&asked) }).await;
            this.update_in(cx, |v, window, cx| {
                v.asking = None;
                cx.notify();
                match answer {
                    Ok(found) if add => v.found(&id, &name, found, window, cx),
                    Ok(found) => ui::message_dialog(window, cx, DialogKind::Info, name, format!("It answered, and offers {} models.", found.len())),
                    Err(e) => ui::message_dialog(window, cx, DialogKind::Error, name, ui::truncate(&e, 1000)),
                }
            })
            .ok();
        })
        .detach();
    }

    /// Offer the models not listed yet, in the form, where the user can drop some.
    fn found(&mut self, id: &str, name: &str, found: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let known: Vec<String> = self.providers.borrow().iter().filter(|(p, _)| p.id == id).flat_map(|(p, _)| model::models(p)).map(|m| m.reference).collect();
        let new: Vec<String> = found.into_iter().filter(|m| !known.contains(&format!("{id}/{m}"))).collect();
        if new.is_empty() {
            ui::message_dialog(window, cx, DialogKind::Info, name.to_string(), "All of its models are listed already.");
        } else {
            self.edit(id, &new, window, cx);
        }
    }
}

/// An id for a provider of this name that no other has.
fn free_id(name: &str) -> String {
    let name = name.to_lowercase();
    let words: Vec<&str> = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mut base = if words.is_empty() { "provider".into() } else { words.join("-") };
    base.truncate(30);
    let taken = &config::get().providers;
    let (mut id, mut n) = (base.clone(), 1);
    while !model::usable_id(&id) || taken.contains_key(&id) {
        n += 1;
        id = format!("{base}-{n}");
    }
    id
}

impl Render for Models {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chosen = self.selected(cx);
        let (none, busy) = (chosen.is_none(), chosen.is_none() || self.asking.is_some());
        let buttons = ui::same_size(
            vec![
                ui::button("provider-edit", "Edit").disabled(none).on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.edit_selected(window, cx))),
                ui::button_tip("provider-test", "Test", "See whether the provider answers")
                    .disabled(busy)
                    .on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.ask(false, window, cx))),
                ui::button_tip("provider-fetch", "Fetch models", "Ask the provider which models it has")
                    .disabled(busy)
                    .on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.ask(true, window, cx))),
                ui::button_tip("provider-add", "Add", "Add a server of your own that speaks like OpenAI or Anthropic").on_click(cx.listener(|v, _: &ClickEvent, window, cx| {
                    let form = Form::new(None, &[], window, cx);
                    v.show(form, window, cx);
                })),
                ui::button_tip("provider-remove", "Remove", "Remove a provider you have added")
                    .disabled(!chosen.is_some_and(|(.., custom)| custom))
                    .on_click(cx.listener(|v, _: &ClickEvent, window, cx| v.remove(window, cx))),
            ],
            cx,
        );
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(sections::beside_table(ui::button_column(buttons), table("providers-table", &self.table, 652., ui::tall(220.))))
            .children(self.asking.as_ref().map(|name| sections::text(&format!("Asking {name} for its models..."))))
    }
}

struct Form {
    /// None while the provider is being added.
    id: Option<String>,
    custom: bool,
    hint: String,
    name: Entity<InputState>,
    format: Entity<ComboState>,
    url: Entity<InputState>,
    key: Entity<InputState>,
    models: Entity<TextareaState>,
}

impl Form {
    fn new(provider: Option<&Provider>, found: &[String], window: &mut Window, cx: &mut App) -> Self {
        let settings = provider.and_then(|p| config::get().providers.get(&p.id).cloned()).unwrap_or_default();
        let custom = provider.is_none_or(|p| p.custom);
        let url = settings.base_url.unwrap_or_default();
        let default = match provider {
            Some(p) if !custom && url.is_empty() => p.base_url.clone(),
            Some(_) if !custom => "The provider's own".into(),
            _ => "http://127.0.0.1:8000/v1".into(),
        };
        let hint = match provider {
            Some(p) if !custom && !p.envs.is_empty() => {
                let sign_in = if p.key() == Key::SignIn { " Without either, \"ant auth login\" is used." } else { "" };
                format!("Or set {} before RustSuite starts.{sign_in}", p.envs.join(" or "))
            }
            _ => "Leave it empty if the server asks for none.".into(),
        };
        let key = provider.and_then(|p| secret(&key_file(&p.id))).unwrap_or_default();
        let format = FORMATS.iter().position(|(f, _)| Some(*f) == settings.format).unwrap_or(0);
        let models = [settings.models.as_slice(), found].concat().join("\n");
        Form {
            id: provider.map(|p| p.id.clone()),
            custom,
            hint,
            name: cx.new(|cx| ui::field_state(&provider.map(|p| p.name.clone()).unwrap_or_default(), window, cx)),
            format: cx.new(|cx| ui::combo_state(FORMATS.map(|(_, name)| name), Some(format), window, cx)),
            url: cx.new(|cx| ui::field_state(&url, window, cx).placeholder(default)),
            key: cx.new(|cx| ui::password_state(&key, window, cx)),
            models: cx.new(|cx| TextareaState::new(window, cx).default_value(models)),
        }
    }

    fn draw(&self, cx: &App) -> AnyElement {
        let mut rows = Vec::new();
        if self.custom {
            rows.push(FormRow::new("Name:", ui::field(&self.name).id("provider-name")));
            rows.push(FormRow::new("Speaks:", ui::combo(&self.format)));
        } else {
            rows.push(FormRow::new("Provider:", ui::label(&self.name.read(cx).value())));
        }
        rows.push(FormRow::new("Address:", ui::field(&self.url).id("provider-url")));
        rows.push(FormRow::new("API key:", ui::field(&self.key).id("provider-key")));
        rows.push(FormRow::new("", ui::note(&self.hint, cx)));
        rows.push(FormRow::new("More models:", area("provider-models", &self.models, 90., cx)));
        rows.push(FormRow::new("", ui::note("The ids of models to offer beside those known, one on a line.", cx)));
        ui::form(rows, cx).into_any_element()
    }
}
