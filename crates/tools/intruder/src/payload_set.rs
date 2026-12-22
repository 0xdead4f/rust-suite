//! One payload set: its type, counts, generator configuration and processing.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use gpui_kit::component::IndexPath;
use gpui_kit::component::select::SelectEvent;
use gpui_kit::*;
use parking_lot::Mutex;
use rustsuite_core::intruder::{self as model, Config};
use rustsuite_ui::sections;
use rustsuite_ui::theme::palette;
use rustsuite_ui::ui::{self, ComboItem, ComboState, UiFont as _};

use crate::Changed;
use crate::generators::{self, Generators};
use crate::payload_processor::PayloadProcessor;
use crate::payloads_panel::label_width;

pub struct PayloadSet {
    model: Arc<Mutex<model::PayloadSet>>,
    index: usize,
    kind: Entity<ComboState>,
    labels: Vec<String>,
    generators: Generators,
    processor: Entity<PayloadProcessor>,
    /// The payload and request counts, written by the payloads panel.
    pub(crate) counts: [SharedString; 2],
}

impl EventEmitter<Changed> for PayloadSet {}

impl PayloadSet {
    pub fn new(index: usize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = Arc::new(Mutex::new(model::PayloadSet::new()));
        let labels = generators::labels();
        let kind = cx.new(|cx| ui::combo_state(labels.clone(), Some(0), window, cx));
        cx.subscribe(&kind, |v: &mut Self, _, e: &SelectEvent<Vec<ComboItem>>, cx| {
            if let SelectEvent::Confirm(Some(label)) = e
                && let Some(i) = v.labels.iter().position(|l| l.as_str() == label.as_ref())
            {
                v.model.lock().selected = i;
                cx.emit(Changed);
                cx.notify();
            }
        })
        .detach();
        let generators = Generators::new(&model, window, cx, |_, cx| cx.emit(Changed));
        let processor = cx.new(|cx| PayloadProcessor::new(model.clone(), window, cx));
        PayloadSet { model, index, kind, labels, generators, processor, counts: ["0".into(), "0".into()] }
    }

    /// -1 when unbounded.
    pub fn count(&self) -> i32 {
        self.model.lock().count()
    }

    pub fn payloads(&self, base: &str) -> Vec<String> {
        self.model.lock().payloads(base)
    }

    /// The processed payloads, and each as sent against what it was before URL-encoding, where they differ.
    pub fn materialise(&self, base: &str) -> (Vec<String>, HashMap<String, String>) {
        self.model.lock().materialise(base)
    }

    pub fn uses_base(&self) -> bool {
        self.model.lock().uses_base()
    }

    pub fn set_base(&self, base: Vec<String>) {
        self.model.lock().set_base(base);
    }

    pub(crate) fn model(&self) -> &Arc<Mutex<model::PayloadSet>> {
        &self.model
    }

    pub fn apply(&mut self, prefix: &str, m: &BTreeMap<String, String>, window: &mut Window, cx: &mut Context<Self>) {
        model::payload_set_config(&mut self.model.lock(), &mut Config::In(m), prefix);
        let selected = self.model.lock().selected;
        self.kind.update(cx, |s, cx| s.set_selected_index(Some(IndexPath::new(selected)), window, cx));
        self.generators.load(window, cx);
        self.processor.update(cx, |p, cx| p.load(window, cx));
        cx.emit(Changed);
        cx.notify();
    }
}

fn count(text: SharedString) -> Div {
    div().plain_font().text_color(palette().text).child(ui::text(text))
}

impl Render for PayloadSet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = label_width(cx);
        let [payloads, requests] = self.counts.clone();
        let type_row = sections::column(
            5.,
            [
                ui::labelled("Payload type:", width, ui::combo(&self.kind), 22.).into_any_element(),
                ui::labelled("Payload count:", width, count(payloads), 20.).into_any_element(),
                ui::labelled("Request count:", width, count(requests), 20.).into_any_element(),
            ],
        )
        .pl(px(10.))
        .pb(px(10.))
        .pr(px(10.));
        let selected = self.model.lock().selected;
        let simple_list = "This payload type lets you configure a simple list of strings that are used as payloads.";
        let config = ui::section("payload-configuration", "Payload configuration", (selected == 0).then_some(simple_list), self.generators.view(selected));
        // Each set keeps the fold state of its own sections.
        div().id(("payload-set", self.index)).w_full().child(sections::column(
            0.,
            [sections::fill(type_row).into_any_element(), div().w_full().child(config).into_any_element(), div().w_full().child(self.processor.clone()).into_any_element()],
        ))
    }
}
