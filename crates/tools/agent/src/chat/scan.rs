//! "AI scan": asks how to scan what was sent here, starts it in the background, and says when one is over.

use std::cell::RefCell;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::*;
use rustsuite_core::agent::chats::{Attachment, State, Summary};
use rustsuite_core::agent::config::Mode;
use rustsuite_core::agent::mcp_client::written_out;
use rustsuite_core::agent::scan::Scan;
use rustsuite_core::agent::{config, model, subagents};
use rustsuite_core::core::HttpService;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, DialogKind, OptionDialog, UiFont as _};
use rustsuite_ui::{glyphs, shell};

use super::Chat;
use super::input::settings;
use crate::NAME;
use crate::sink::Sent;

/// What one scan is about.
#[derive(Default)]
struct Plan {
    scan: Scan,
    attached: Vec<Attachment>,
    /// The targets with something that is not in Target scope yet.
    added: Vec<HttpService>,
    /// How many requests are left out, because the scope excludes them.
    excluded: usize,
    /// The project it is for, by the [number](Chat::projects) it was opened as.
    project: usize,
}

impl Plan {
    /// And what of `sent` may be scanned.
    fn new(chat: &Chat, mut sent: Vec<Sent>) -> (Self, Vec<Sent>) {
        let scope = chat.agent.ctx.scope();
        let mut plan = Plan { project: chat.projects, ..Default::default() };
        sent.retain(|one| {
            let Some((service, path)) = one.to.as_ref().filter(|(service, _)| !service.host().is_empty()) else { return false };
            if !scope.is_in_scope(service, path.as_str()) {
                if scope.exclude().iter().any(|rule| rule.matches(service, Some(path))) {
                    plan.excluded += 1;
                    return false;
                }
                if !plan.added.contains(service) {
                    plan.added.push(service.clone());
                }
            }
            if !plan.scan.targets.contains(service) {
                plan.scan.targets.push(service.clone());
            }
            true
        });
        (plan, sent)
    }

    fn attach(&mut self, sent: Vec<Sent>) {
        for (attachment, hosts) in sent.into_iter().map(|one| (one.made)()) {
            hosts.iter().for_each(|host| self.scan.allow(host));
            if !self.attached.contains(&attachment) {
                self.attached.push(attachment);
            }
        }
    }

    /// What the user is asked to agree to, in paragraphs: every host and every provider by name.
    fn about(&self, model: &str, readers: &Readers) -> Vec<String> {
        let targets = &self.scan.targets;
        let hosts = named(targets);
        let of = if targets.len() > 4 { format!("{} hosts", targets.len()) } else { hosts.clone() };
        let names = listed(self.scan.names.iter().map(|name| written_out(name)).collect());
        let names = if names.is_empty() { names } else { format!(" They may ask for {names} there, as what you chose does.") };
        let mut about = vec![
            format!("{} of {of}", requests(self.attached.len())),
            "A passive scan only reads what was recorded and sends nothing.".into(),
            format!("An active scan also sends test requests to {hosts}, without asking about each.{names} Run it only where you are allowed to test."),
            format!("What is scanned goes to {}, for {} to read.", written_out(&readers.provider), model::name(model)),
        ];
        if !readers.others.is_empty() {
            about.push(format!("Its subagents may pass parts of it to {} too, for the models they use.", listed(readers.others.iter().map(|name| written_out(name)).collect())));
        }
        if !self.added.is_empty() {
            let added = if targets.len() > 4 && self.added.len() == targets.len() { "them all".into() } else { named(&self.added) };
            about.push(format!("Either scan adds {added} to Target scope."));
        }
        if self.excluded > 0 {
            about.push(format!("{} left out: Target scope excludes them.", requests(self.excluded)));
        }
        about
    }
}

fn requests(n: usize) -> String {
    if n == 1 { "1 request".into() } else { format!("{n} requests") }
}

fn named(services: &[HttpService]) -> String {
    listed(services.iter().map(|s| written_out(&s.url())).collect())
}

fn listed(mut names: Vec<String>) -> String {
    match names.pop() {
        Some(last) if !names.is_empty() => format!("{} and {last}", names.join(", ")),
        last => last.unwrap_or_default(),
    }
}

/// The providers that get what is scanned.
struct Readers {
    /// That of the model.
    provider: String,
    /// Those of the subagents, where they use others.
    others: Vec<String>,
}

impl Readers {
    /// Nothing while the provider of `model` cannot be used. It reads files: keys, and the subagents.
    fn of(model: &str) -> Option<Self> {
        let (config, providers) = (config::get(), model::providers());
        let id = |model: &str| model.split('/').next().unwrap_or_default().to_string();
        let provider = providers.iter().find(|p| p.id == id(model) && p.ready())?.name.clone();
        let helpers = if config.tools.get(subagents::TOOL).is_none_or(|mode| *mode == Mode::Allow) { subagents::usable() } else { Vec::new() };
        let mut others = Vec::new();
        for other in helpers.into_iter().filter_map(|helper| helper.model.or_else(|| config.subagent_model.clone())).map(|model| id(&model)) {
            let name = providers.iter().find(|p| p.id == other).map_or(other, |p| p.name.clone());
            if name != provider && !others.contains(&name) {
                others.push(name);
            }
        }
        Some(Readers { provider, others })
    }
}

impl Chat {
    /// Ask how to scan what "AI scan" sent.
    pub(super) fn take_scan(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let sent = self.agent.scans.take();
        if sent.is_empty() {
            return;
        }
        // It may come from a window of its own, such as the results of an attack.
        window.activate_window();
        let (mut plan, sent) = Plan::new(self, sent);
        if sent.is_empty() {
            let why =
                if plan.excluded > 0 { "Target scope excludes everything you chose, so the agent may not scan it." } else { "Only HTTP requests with a target can be scanned." };
            return ui::message_dialog(window, cx, DialogKind::Info, "AI scan", why);
        }
        let model = config::get().model.clone();
        let asked = model.clone();
        let made = cx.background_executor().spawn(async move {
            plan.attach(sent);
            (plan, Readers::of(&asked))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (plan, readers) = made.await;
            this.update_in(cx, |_, window, cx| match readers {
                Some(readers) => offer(plan, model, &readers, window, cx),
                None => unready(&model, window, cx),
            })
            .ok();
        })
        .detach();
    }

    fn scan(&mut self, plan: Plan, model: &str, active: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Its scope is not this one's, nor are its chats.
        if plan.project != self.projects {
            return ui::message_dialog(window, cx, DialogKind::Info, "AI scan", "Another project was opened since, so nothing is scanned.");
        }
        let ctx = &self.agent.ctx;
        if !plan.added.is_empty() {
            for service in &plan.added {
                ctx.scope().include_url(service, None, true);
            }
            ctx.scope_changed();
        }
        let id = self.agent.chats.scan(model, Scan { active, ..plan.scan }, &plan.attached);
        self.tell("AI scan started", format!("It runs in the background. Click to watch {} being scanned.", requests(plan.attached.len())), id, window, cx);
    }

    /// Say that a scan is over, unless it is being watched.
    pub(super) fn scan_over(&self, scan: &Summary, window: &mut Window, cx: &mut Context<Self>) {
        shell::badge_tool(NAME, cx);
        if self.open.as_ref() == Some(&scan.id) && shell::selected_tool(cx) == NAME && window.is_window_active() {
            return;
        }
        let found = match (scan.findings, scan.worst) {
            (0, _) if scan.failed => "It stopped before it was finished.".into(),
            (0, _) => "It found nothing new that it could show.".into(),
            (1, Some(worst)) => format!("1 finding, {}.", worst.name().to_lowercase()),
            (n, Some(worst)) => format!("{n} findings, the worst {}.", worst.name().to_lowercase()),
            (n, None) => format!("{n} findings."),
        };
        self.tell(if scan.failed { "AI scan stopped" } else { "AI scan finished" }, format!("{}: {found}", written_out(&scan.title)), scan.id.clone(), window, cx);
    }

    /// A note over the window that leads to the chat `id`. There is one for each chat.
    fn tell(&self, title: &'static str, text: String, id: String, window: &mut Window, cx: &mut Context<Self>) {
        let (view, key) = (cx.entity().downgrade(), SharedString::from(id.clone()));
        let text = SharedString::from(text);
        let drawn = move |_: &mut Notification, _: &mut Window, _: &mut Context<Notification>| {
            div().plain_font().text_color(palette().text).child(div().bold_font().child(ui::text(title))).child(ui::text(text.clone())).into_any_element()
        };
        let note = Notification::new().id1::<Scan>(key).icon(glyphs::sparkle(16., palette().accent).icon()).content(drawn).on_click(move |_, window, cx| {
            let id = id.clone();
            view.update(cx, |v, cx| v.show(Some(id), window, cx)).ok();
            shell::select_tool(NAME, cx);
        });
        window.push_notification(note, cx);
    }

    /// The scans of `now` that were at work in `before`, or not there yet.
    pub(super) fn ended(before: &[Summary], now: &[Summary]) -> Vec<Summary> {
        let was = |id: &str| before.iter().find(|c| c.id == id).map(|c| c.state);
        now.iter().filter(|c| c.scanning && c.state == State::Idle && was(&c.id) != Some(State::Idle)).cloned().collect()
    }
}

fn offer(plan: Plan, model: String, readers: &Readers, window: &mut Window, cx: &mut Context<Chat>) {
    let about = plan.about(&model, readers);
    let (plan, view) = (RefCell::new(Some(plan)), cx.entity().downgrade());
    OptionDialog::new("AI scan").width(ui::em(480.)).buttons(&["Cancel", "Passive scan", "Active scan"]).primary(1).show(
        window,
        cx,
        move |_, _| {
            let text =
                about.iter().enumerate().map(|(i, text)| div().child(if i == 0 { div().bold_font().child(ui::text(text.clone())) } else { div().child(ui::text(text.clone())) }));
            let text = div().flex().flex_col().gap(px(8.)).children(text);
            div().max_h(px(ui::tall(320.))).overflow_y_scrollbar().id("agent-scan-about").child(text).into_any_element()
        },
        move |answer, window, cx| {
            if let (Some(how @ (1 | 2)), Some(plan)) = (answer, plan.take()) {
                view.update(cx, |v, cx| v.scan(plan, &model, how == 2, window, cx)).ok();
            }
        },
    );
}

fn unready(model: &str, window: &mut Window, cx: &mut App) {
    let text = format!("{} cannot be used yet. Save an API key for it in Settings, or choose another model in the AI Agent tab.", model::name(model));
    OptionDialog::new("AI scan").kind(DialogKind::Info).buttons(&["Cancel", "Open settings"]).primary(1).show(
        window,
        cx,
        move |_, _| ui::text(text.clone()).into_any_element(),
        |answer, window, cx| {
            if answer == Some(1) {
                settings(window, cx);
            }
        },
    );
}
