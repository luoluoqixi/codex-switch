use super::{
    discovery::Request,
    draft::{Draft, ProviderAction},
    *,
};
use anyhow::{Context as _, Result, ensure};
use gpui_kit::component::{scroll::ScrollableElement, switch::Switch};
use std::collections::BTreeMap;

const DEFAULTS: [&str; 5] = [
    "model_provider",
    "model",
    "review_model",
    "model_reasoning_effort",
    "web_search",
];
const FEATURES: [&str; 3] = ["api_key_model_discovery", "image_generation", "goals"];
const PROVIDER: [&str; 6] = [
    "name",
    "base_url",
    "model_catalog_url",
    "experimental_bearer_token",
    "wire_api",
    "requires_openai_auth",
];
const GATEWAY: [&str; 5] = ["enabled", "url", "apiKey", "wireProtocol", "defaultModelId"];

struct Field {
    input: Entity<InputState>,
    initial: String,
    _change: Subscription,
}
impl Field {
    fn new(
        initial: String,
        secret: bool,
        placeholder: &'static str,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Self {
        let input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .masked(secret)
                .default_value(initial.clone())
        });
        let change = cx.subscribe(&input, |this, _, event, cx| {
            if matches!(event, InputEvent::Change) {
                this.error.clear();
                this.message.clear();
                if let WindowContent::Editor(e) = &mut this.content {
                    e.discard_pending = false;
                }
                cx.notify();
            }
        });
        Self {
            input,
            initial,
            _change: change,
        }
    }
    fn header(
        key: String,
        value: String,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> (Self, Self) {
        (
            Field::new(key, false, crate::tr!("visual.header_name"), window, cx),
            Field::new(value, true, crate::tr!("visual.header_value"), window, cx),
        )
    }
    fn text(&self, cx: &App) -> String {
        self.input.read(cx).value().to_string()
    }
    fn changed(&self, cx: &App) -> bool {
        self.input.read(cx).value().as_ref() != self.initial
    }
}

pub(super) struct Form {
    json: bool,
    fields: BTreeMap<&'static str, Field>,
    headers: Vec<(Field, Field)>,
    original_headers: Vec<String>,
    provider: String,
    providers: Vec<String>,
    pending_delete: bool,
    expanded: bool,
    original_models: Vec<String>,
    manual_models: Vec<String>,
    models: Vec<String>,
    available: Vec<String>,
    loading: bool,
    fetch_error: String,
}

fn path<'a>(json: bool, provider: &'a str, key: &'a str) -> Vec<&'a str> {
    if json {
        vec![
            if key == "defaultModelId" {
                "models"
            } else {
                "gateway"
            },
            key,
        ]
    } else if FEATURES.contains(&key) {
        vec!["features", key]
    } else if DEFAULTS.contains(&key) {
        vec![key]
    } else {
        vec!["model_providers", provider, key]
    }
}

impl Form {
    pub(super) fn new(
        doc: &Draft,
        selected: Option<String>,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Self {
        let json = matches!(doc, Draft::Gateway(_));
        let providers = doc.keys(&["model_providers"]);
        let active = doc.get(&["model_provider"]);
        let provider = selected
            .filter(|p| providers.contains(p))
            .or_else(|| providers.contains(&active).then_some(active))
            .or_else(|| providers.first().cloned())
            .unwrap_or_default();
        let mut fields = BTreeMap::new();
        let keys = if json {
            GATEWAY.to_vec()
        } else {
            [DEFAULTS.as_slice(), &FEATURES, &PROVIDER].concat()
        };
        for key in keys {
            fields.insert(
                key,
                Field::new(
                    doc.get(&path(json, &provider, key)),
                    matches!(key, "apiKey" | "experimental_bearer_token"),
                    "",
                    window,
                    cx,
                ),
            );
        }
        fields.insert("id", Field::new(provider.clone(), false, "", window, cx));
        if json {
            let model = Field::new(
                String::new(),
                false,
                crate::tr!("visual.model_hint"),
                window,
                cx,
            );
            cx.subscribe_in(&model.input, window, |this, _, event, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. }) {
                    this.visual_action(Action::AddModel, window, cx);
                }
            })
            .detach();
            fields.insert("new_model", model);
        }
        let mut prefix = path(
            json,
            &provider,
            if json {
                "customHeaders"
            } else {
                "http_headers"
            },
        );
        let original_headers = doc.keys(&prefix);
        let mut headers = vec![];
        for key in &original_headers {
            prefix.push(key);
            headers.push(Field::header(key.clone(), doc.get(&prefix), window, cx));
            prefix.pop();
        }
        let models = doc.models();
        Self {
            json,
            fields,
            original_headers,
            headers,
            provider,
            providers,
            pending_delete: false,
            expanded: true,
            original_models: models.clone(),
            manual_models: vec![],
            models,
            available: vec![],
            loading: false,
            fetch_error: String::new(),
        }
    }

    fn headers_changed(&self, cx: &App) -> bool {
        self.headers.len() != self.original_headers.len()
            || self
                .headers
                .iter()
                .zip(&self.original_headers)
                .any(|((k, v), name)| k.changed(cx) || v.changed(cx) || &k.initial != name)
    }
    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.fields
            .iter()
            .any(|(k, f)| *k != "new_model" && f.changed(cx))
            || self.headers_changed(cx)
            || self.models != self.original_models
    }
    fn id(&self, cx: &App) -> String {
        self.fields["id"].text(cx)
    }
    pub(super) fn apply(&self, text: &str, cx: &App) -> Result<Draft> {
        let mut doc = Draft::parse(text, self.json)?;
        for (&key, field) in &self.fields {
            if !matches!(key, "id" | "new_model") && field.changed(cx) {
                doc.put(
                    &path(self.json, &self.provider, key),
                    &field.text(cx),
                    FEATURES.contains(&key) || matches!(key, "requires_openai_auth" | "enabled"),
                )?;
            }
        }
        if self.headers_changed(cx) {
            let mut prefix = path(
                self.json,
                &self.provider,
                if self.json {
                    "customHeaders"
                } else {
                    "http_headers"
                },
            );
            let mut names = BTreeSet::new();
            let headers = self
                .headers
                .iter()
                .map(|(k, v)| (k.text(cx), v.text(cx)))
                .collect::<Vec<_>>();
            for key in &self.original_headers {
                if !headers.iter().any(|(k, _)| k == key) {
                    prefix.push(key);
                    doc.put(&prefix, "", false)?;
                    prefix.pop();
                }
            }
            for (key, val) in &headers {
                ensure!(
                    !key.is_empty()
                        && names.insert(key.to_ascii_lowercase())
                        && reqwest::header::HeaderName::from_bytes(key.as_bytes()).is_ok(),
                    crate::tr!("visual.header_error")
                );
                prefix.push(key);
                if doc.get(&prefix) != *val || !self.original_headers.contains(key) {
                    doc.put_header(&prefix, val)?;
                }
                prefix.pop();
            }
        }
        if self.models != self.original_models {
            doc.set_models(&self.models)?;
        }
        if self.fields["id"].changed(cx) {
            doc.provider(ProviderAction::Rename(&self.provider), &self.id(cx))?;
        }
        Ok(doc)
    }
    fn request(&self, text: &str, cx: &App) -> Result<Request> {
        Request::new(&self.apply(text, cx)?, &self.id(cx))
    }

    fn input(&self, key: &'static str, busy: bool) -> Input {
        Input::new(&self.fields[key].input)
            .id(key)
            .aria_label(key)
            .disabled(busy)
            .when(
                matches!(key, "apiKey" | "experimental_bearer_token"),
                |input| input.mask_toggle(),
            )
    }
    fn row(
        &self,
        key: &'static str,
        label: &'static str,
        choices: &[&str],
        busy: bool,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Div {
        let mut line = row().child(field_label(label));
        let boolean = FEATURES.contains(&key) || key == "requires_openai_auth";
        if !boolean {
            line = line.child(div().min_w_0().flex_1().child(self.input(key, busy)));
        }
        if !choices.is_empty() {
            let choices = choices.iter().map(|v| v.to_string()).collect::<Vec<_>>();
            let input = self.fields[key].input.clone();
            let current = self.fields[key].text(cx);
            let name = move |s: &str| match s {
                "" => crate::tr!("visual.default").to_string(),
                "true" if boolean => crate::tr!("visual.on").into(),
                "false" if boolean => crate::tr!("visual.off").into(),
                _ => s.to_owned(),
            };
            let button = Button::new(("choices", input.entity_id()))
                .outline()
                .icon(IconName::ChevronDown)
                .accessibility_label(label)
                .disabled(busy)
                .when(boolean, |b| b.label(name(&current)))
                .dropdown_menu(move |mut menu, _, _| {
                    for choice in &choices {
                        let input = input.clone();
                        let value = choice.clone();
                        menu = menu.item(
                            PopupMenuItem::new(name(choice))
                                .checked(*choice == current)
                                .on_click(move |_, window, cx| {
                                    input.update(cx, |input, cx| {
                                        input.replace_all(value.clone(), window, cx)
                                    });
                                }),
                        );
                    }
                    menu
                });
            line = line.child(button);
        }
        line
    }
    fn headers(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> Div {
        let mut block = column().gap_2().flex_1();
        for (index, (key, val)) in self.headers.iter().enumerate() {
            block = block.child(
                row()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&key.input)
                                .aria_label(crate::tr!("visual.header_name"))
                                .disabled(busy),
                        ),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&val.input)
                                .aria_label(crate::tr!("visual.header_value"))
                                .disabled(busy)
                                .mask_toggle(),
                        ),
                    )
                    .child(icon_button(
                        ("remove-header", index),
                        IconName::X,
                        crate::tr!("visual.remove_header"),
                        Action::RemoveHeader(index),
                        busy,
                        cx,
                    )),
            );
        }
        row()
            .items_start()
            .child(
                field_label(crate::tr!("visual.headers"))
                    .h_8()
                    .flex()
                    .items_center(),
            )
            .child(
                block.child(
                    row().h_8().child(
                        button("add-header", Action::AddHeader, busy, cx)
                            .icon(IconName::Plus)
                            .label(crate::tr!("visual.add_header")),
                    ),
                ),
            )
    }

    fn discovery(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> Button {
        button("fetch-models", Action::Fetch, busy || self.loading, cx)
            .icon(IconName::RefreshCw)
            .label(crate::tr!("visual.fetch"))
            .loading(self.loading)
    }

    fn discovery_status(&self, cx: &App) -> Option<Div> {
        if !self.fetch_error.is_empty() {
            Some(
                div()
                    .text_xs()
                    .text_color(cx.theme().danger)
                    .child(self.fetch_error.clone()),
            )
        } else if !self.loading && !self.available.is_empty() {
            Some(hint(
                crate::tr!("visual.count"; count = self.available.len()),
                cx,
            ))
        } else {
            None
        }
    }

    pub(super) fn render(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> AnyElement {
        let body = if self.json {
            self.gateway(busy, cx)
        } else {
            self.codex(busy, cx)
        };
        div()
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .id("visual-scroll")
            .child(body.pb_4().pr_3())
            .into_any_element()
    }

    fn codex(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> Div {
        let mut providers = vec!["", "openai"];
        providers.extend(
            self.providers
                .iter()
                .filter(|s| s.as_str() != "openai")
                .map(String::as_str),
        );
        let suggestions = self
            .available
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>();
        let mut defaults = section(cx).child(heading(crate::tr!("visual.defaults")));
        for (key, label, values) in [
            (
                "model_provider",
                crate::tr!("visual.provider"),
                providers.as_slice(),
            ),
            ("model", crate::tr!("visual.model"), &suggestions),
            ("review_model", crate::tr!("visual.review"), &suggestions),
            (
                "model_reasoning_effort",
                crate::tr!("visual.effort"),
                &["", "none", "minimal", "low", "medium", "high", "xhigh"],
            ),
            (
                "web_search",
                crate::tr!("visual.search"),
                &["", "disabled", "cached", "live"],
            ),
        ] {
            defaults = defaults.child(self.row(key, label, values, busy, cx));
        }
        let mut group = section(cx).child(
            heading(crate::tr!("visual.providers")).child(
                button("add-provider", Action::Add, busy, cx)
                    .icon(IconName::Plus)
                    .label(crate::tr!("visual.add")),
            ),
        );
        if self.providers.is_empty() {
            group = group.child(hint(crate::tr!("visual.no_providers"), cx));
        } else {
            group = group.child(self.provider_bar(busy, cx));
        }
        if self.expanded && !self.provider.is_empty() {
            group = group.child(self.row("id", "ID", &[], busy || self.provider == "openai", cx));
            for (key, label) in PROVIDER.into_iter().zip([
                crate::tr!("visual.name"),
                "Base URL",
                "Model catalog URL",
                "Bearer token",
                "Wire API",
                crate::tr!("visual.auth"),
            ]) {
                let line = self.row(
                    key,
                    label,
                    match key {
                        "requires_openai_auth" => &["", "true", "false"],
                        "wire_api" => &["", "responses"],
                        _ => &[],
                    },
                    busy,
                    cx,
                );
                if key == "model_catalog_url" {
                    group = group.child(line.child(self.discovery(busy, cx))).children(
                        self.discovery_status(cx)
                            .map(|status| row().child(field_label("")).child(status)),
                    );
                } else {
                    group = group.child(line);
                }
            }
            group = group.child(self.headers(busy, cx));
        }
        let mut features = section(cx).child(heading(crate::tr!("visual.features")));
        for (key, label) in FEATURES.into_iter().zip([
            crate::tr!("visual.discover"),
            crate::tr!("visual.image"),
            crate::tr!("visual.goals"),
        ]) {
            features = features.child(self.row(key, label, &["", "true", "false"], busy, cx));
        }
        column().child(defaults).child(group).child(features)
    }

    fn provider_bar(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> Div {
        let active = self.fields["model_provider"].text(cx);
        let edited_id = self.id(cx);
        let is_default = active == self.provider || (!edited_id.is_empty() && active == edited_id);
        let mut tabs = row().flex_1().flex_wrap().gap_1();
        for (i, id) in self.providers.iter().enumerate() {
            let current = *id == self.provider;
            let selected = current && self.expanded;
            let default = if current { is_default } else { *id == active };
            let title = if current && !edited_id.is_empty() {
                &edited_id
            } else {
                id
            };
            let description = if default {
                format!("{} · {}", title, crate::tr!("visual.provider"))
            } else {
                title.clone()
            };
            tabs = tabs.child(
                button(("provider", i), Action::Select(id.clone()), busy, cx)
                    .max_w(px(180.))
                    .label(title.clone())
                    .accessibility_label(description.clone())
                    .tooltip(description)
                    .when(default, |b| b.icon(IconName::StarFill))
                    .selected(selected)
                    .when(selected, |b| {
                        b.bg(cx.theme().background).shadow_xs().font_semibold()
                    }),
            );
        }
        let bar = toolbar(cx).child(tabs);
        if !self.expanded {
            return bar;
        }
        let actions = if self.pending_delete {
            row()
                .gap_1()
                .child(
                    button("cancel-delete", Action::Cancel, busy, cx)
                        .label(crate::tr!("native_prompt.cancel")),
                )
                .child(
                    button("delete-provider", Action::Delete, busy, cx)
                        .danger()
                        .label(crate::tr!("visual.confirm")),
                )
        } else {
            row()
                .gap_1()
                .when(!is_default, |r| {
                    r.child(
                        button(
                            "activate-provider",
                            Action::Activate,
                            busy || edited_id.trim().is_empty(),
                            cx,
                        )
                        .icon(IconName::Star)
                        .label(crate::tr!("visual.set_default"))
                        .tooltip(crate::tr!("visual.activate"))
                        .accessibility_label(crate::tr!("visual.activate")),
                    )
                })
                .child(icon_button(
                    "copy-provider",
                    IconName::Copy,
                    crate::tr!("visual.copy"),
                    Action::Copy,
                    busy,
                    cx,
                ))
                .child(icon_button(
                    "delete-provider",
                    IconName::Trash,
                    crate::tr!("visual.remove_provider"),
                    Action::Delete,
                    busy || self.provider == "openai",
                    cx,
                ))
        };
        bar.child(actions.border_l_1().border_color(cx.theme().border).pl_2())
    }

    fn gateway(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> Div {
        let enabled = self.fields["enabled"].text(cx) == "true";
        let mut group = section(cx).child(
            heading(crate::tr!("ag.gateway")).child(
                Switch::new("gateway-enabled")
                    .checked(enabled)
                    .accessibility_label(crate::tr!("visual.enabled"))
                    .disabled(busy)
                    .on_click(cx.listener(|this, checked, window, cx| {
                        this.visual_action(Action::Enable(*checked), window, cx)
                    })),
            ),
        );
        if !enabled {
            return column().child(
                group.child(
                    div()
                        .text_sm()
                        .text_color(cx.theme().muted_foreground)
                        .child(crate::tr!("visual.disabled_hint")),
                ),
            );
        }
        group = group
            .child(self.row("url", crate::tr!("visual.address"), &[], busy, cx))
            .child(self.row("apiKey", "API Key", &[], busy, cx))
            .child(self.row(
                "wireProtocol",
                crate::tr!("visual.protocol"),
                &["", "genai", "openai"],
                busy,
                cx,
            ))
            .child(self.headers(busy, cx));
        let choices = self.models.iter().map(String::as_str).collect::<Vec<_>>();
        let list = section(cx)
            .child(heading(crate::tr!("visual.models")).child(self.discovery(busy, cx)))
            .children(self.discovery_status(cx))
            .child(self.row(
                "defaultModelId",
                crate::tr!("visual.model"),
                &choices,
                busy,
                cx,
            ))
            .child(
                row()
                    .child(field_label(crate::tr!("visual.add_model")))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(self.input("new_model", busy)),
                    )
                    .child(
                        icon_button(
                            "add-model",
                            IconName::Plus,
                            crate::tr!("visual.add_model"),
                            Action::AddModel,
                            busy || self.fields["new_model"].text(cx).trim().is_empty(),
                            cx,
                        )
                        .with_variant(gpui_kit::component::button::ButtonVariant::Default)
                        .outline()
                        .with_size(px(32.)),
                    ),
            )
            .child(self.model_list(busy, cx));
        column().child(group).child(list)
    }

    fn model_list(&self, busy: bool, cx: &mut Context<AuxiliaryWindow>) -> Div {
        let models = self.all_models();
        if models.is_empty() {
            return toolbar(cx)
                .justify_center()
                .py_3()
                .child(hint(crate::tr!("visual.empty_models"), cx));
        }
        let default = self.fields["defaultModelId"].text(cx);
        let selected = self.models.iter().collect::<BTreeSet<_>>();
        let mut list = column().gap_0().child(
            toolbar(cx)
                .child(div().flex_1().pl_2().text_xs().child(
                    crate::tr!("visual.selected"; count = selected.len(), total = models.len()),
                ))
                .child(
                    button(
                        "all-models",
                        Action::All,
                        busy || selected.len() == models.len(),
                        cx,
                    )
                    .label(crate::tr!("visual.all")),
                )
                .child(
                    button(
                        "clear-models",
                        Action::None,
                        busy || selected.is_empty(),
                        cx,
                    )
                    .label(crate::tr!("visual.none")),
                ),
        );
        for (i, id) in models.into_iter().enumerate() {
            let is_default = default == id;
            let name = id.clone();
            let label = if is_default {
                crate::tr!("visual.model")
            } else {
                crate::tr!("visual.set_default")
            };
            list = list.child(
                row()
                    .px_2()
                    .py_1()
                    .when(i > 0, |r| r.border_t_1().border_color(cx.theme().border))
                    .child(
                        div().flex_1().min_w_0().child(
                            Checkbox::new(("model-choice", i))
                                .checked(selected.contains(&id))
                                .disabled(busy)
                                .accessibility_label(id.clone())
                                .tooltip(id.clone())
                                .child(div().truncate().child(id.clone()))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.visual_action(Action::Toggle(name.clone()), window, cx)
                                })),
                        ),
                    )
                    .child(
                        icon_button(
                            ("default-model", i),
                            if is_default {
                                IconName::StarFill
                            } else {
                                IconName::Star
                            },
                            label,
                            Action::Default(id),
                            busy,
                            cx,
                        )
                        .toggled(is_default),
                    ),
            );
        }
        list
    }

    fn all_models(&self) -> Vec<String> {
        let mut ids = vec![];
        let mut seen = BTreeSet::new();
        for id in self
            .original_models
            .iter()
            .chain(&self.available)
            .chain(&self.manual_models)
            .chain(&self.models)
        {
            if seen.insert(id) {
                ids.push(id.clone());
            }
        }
        ids
    }
}
fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .min_w_0()
        .flex_shrink_0()
}
fn column() -> Div {
    div().flex().flex_col().gap_3().min_w_0().flex_shrink_0()
}
fn field_label(label: &'static str) -> Div {
    div().w(px(164.)).flex_shrink_0().text_sm().child(label)
}
fn toolbar(cx: &App) -> Div {
    row().rounded_md().bg(cx.theme().muted).p_1()
}
fn hint(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .text_xs()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}
fn heading(label: &'static str) -> Div {
    row().child(div().flex_1().font_semibold().child(label))
}
fn section(cx: &App) -> Div {
    column()
        .p_3()
        .rounded_lg()
        .border_1()
        .border_color(cx.theme().border)
}
#[derive(Clone)]
enum Action {
    Add,
    Copy,
    Select(String),
    Activate,
    Delete,
    Cancel,
    Enable(bool),
    AddHeader,
    RemoveHeader(usize),
    Fetch,
    All,
    None,
    Toggle(String),
    Default(String),
    AddModel,
}
fn button(
    id: impl Into<ElementId>,
    action: Action,
    busy: bool,
    cx: &mut Context<AuxiliaryWindow>,
) -> Button {
    Button::new(id)
        .small()
        .ghost()
        .disabled(busy)
        .on_click(cx.listener(move |this, _, w, cx| this.visual_action(action.clone(), w, cx)))
}

fn icon_button(
    id: impl Into<ElementId>,
    icon: IconName,
    label: &'static str,
    action: Action,
    busy: bool,
    cx: &mut Context<AuxiliaryWindow>,
) -> Button {
    button(id, action, busy, cx)
        .icon(icon)
        .tooltip(label)
        .accessibility_label(label)
}

impl ConfigEditor {
    pub(in crate::targets::codex::view) fn focus(&self, cx: &App) -> FocusHandle {
        if self.active == 0 {
            return self.visual_focus.clone();
        }
        self.current().state.focus_handle(cx)
    }
    pub(super) fn rebuild(
        &mut self,
        selected: Option<String>,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) {
        self.generation += 1;
        let doc = &self.documents[0];
        self.form = Draft::parse(&doc.state.read(cx).value(), doc.file == ConfigFile::Json)
            .map(|d| Form::new(&d, selected, window, cx))
            .map_err(|e| e.to_string());
    }
    fn replace(&mut self, text: String, window: &mut Window, cx: &mut Context<AuxiliaryWindow>) {
        self.documents[0]
            .state
            .update(cx, |s, cx| s.set_value(text, window, cx));
    }
    pub(super) fn sync(
        &mut self,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Result<()> {
        if self.active == 0
            && let Ok(form) = &self.form
            && form.dirty(cx)
        {
            let text = self.documents[0].state.read(cx).value().to_string();
            let draft = form.apply(&text, cx)?;
            let selected = form.id(cx);
            let available = form.available.clone();
            let manual_models = form.manual_models.clone();
            self.replace(draft.render(&text)?, window, cx);
            self.rebuild(Some(selected), window, cx);
            if let Ok(form) = &mut self.form {
                form.available = available;
                form.manual_models = manual_models;
            }
        }
        Ok(())
    }
    fn provider_action(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<AuxiliaryWindow>,
    ) -> Result<()> {
        let form = self
            .form
            .as_ref()
            .ok()
            .context(crate::tr!("visual.shape"))?;
        let text = self.documents[0].state.read(cx).value().to_string();
        let mut draft = form.apply(&text, cx)?;
        let current = form.id(cx);
        let selected = match action {
            Action::Add | Action::Copy => {
                let base = if matches!(action, Action::Copy) {
                    format!("{current}-copy")
                } else {
                    "provider".into()
                };
                let existing = draft.keys(&["model_providers"]);
                let mut id = base.clone();
                let mut i = 2;
                while existing.contains(&id) {
                    id = format!("{base}-{i}");
                    i += 1;
                }
                draft.provider(
                    if matches!(action, Action::Copy) {
                        ProviderAction::Copy(&current)
                    } else {
                        ProviderAction::Add
                    },
                    &id,
                )?;
                Some(id)
            }
            Action::Delete => {
                draft.provider(ProviderAction::Delete(&current), "")?;
                None
            }
            Action::Select(ref id) => Some(id.clone()),
            _ => unreachable!(),
        };
        if form.dirty(cx) || !matches!(action, Action::Select(_)) {
            self.replace(draft.render(&text)?, window, cx);
        }
        self.rebuild(selected, window, cx);
        Ok(())
    }
}

impl AuxiliaryWindow {
    fn visual_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if self.owner.read(cx).operation_pending() {
            return;
        }
        self.message.clear();
        self.error.clear();
        if let Err(e) = self.apply_action(action, window, cx) {
            self.error = e.to_string();
        }
        cx.notify();
    }
    fn apply_action(
        &mut self,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let WindowContent::Editor(editor) = &mut self.content else {
            return Ok(());
        };
        let Ok(form) = &mut editor.form else {
            return Ok(());
        };
        editor.discard_pending = false;
        let set = |key: &str, val: String, window: &mut Window, cx: &mut Context<Self>| {
            form.fields[key]
                .input
                .update(cx, |s, cx| s.set_value(val, window, cx));
        };
        if !matches!(action, Action::Delete) {
            form.pending_delete = false;
        }
        match action {
            Action::Enable(on) => {
                if !on {
                    editor.generation += 1;
                    form.loading = false;
                }
                set("enabled", on.to_string(), window, cx);
            }
            Action::Activate => set("model_provider", form.id(cx), window, cx),
            Action::AddHeader => {
                form.headers
                    .push(Field::header(String::new(), String::new(), window, cx))
            }
            Action::RemoveHeader(i) => {
                form.headers.remove(i);
            }
            Action::Delete if !form.pending_delete => form.pending_delete = true,
            Action::Cancel => (),
            Action::Select(id) if id == form.provider => form.expanded = !form.expanded,
            Action::Select(_) | Action::Add | Action::Copy | Action::Delete => {
                editor.provider_action(action, window, cx)?
            }
            Action::Fetch => {
                let request = form.request(&editor.documents[0].state.read(cx).value(), cx)?;
                form.loading = true;
                form.fetch_error.clear();
                editor.generation += 1;
                let generation = editor.generation;
                let job = cx.background_spawn(async move {
                    let result = request.fetch();
                    (request, result)
                });
                cx.spawn(async move |this, cx| {
                    let (request, result) = job.await;
                    let _ = this.update(cx, |this, cx| {
                        if let WindowContent::Editor(e) = &mut this.content
                            && e.generation == generation
                            && let Ok(form) = &mut e.form
                        {
                            form.loading = false;
                            if form
                                .request(&e.documents[0].state.read(cx).value(), cx)
                                .is_ok_and(|now| now == request)
                            {
                                match result {
                                    Ok(ids) => form.available = ids,
                                    Err(error) => form.fetch_error = error.to_string(),
                                }
                            }
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            Action::All => form.models = form.all_models(),
            Action::None => {
                form.models.clear();
                set("defaultModelId", String::new(), window, cx);
            }
            Action::Default(id) => {
                if !form.models.contains(&id) {
                    form.models.push(id.clone());
                }
                set("defaultModelId", id, window, cx);
            }
            Action::Toggle(id) => {
                if form.models.contains(&id) {
                    form.models.retain(|m| m != &id);
                    if form.fields["defaultModelId"].text(cx) == id {
                        set("defaultModelId", String::new(), window, cx);
                    }
                } else {
                    form.models.push(id);
                }
            }
            Action::AddModel => {
                let id = form.fields["new_model"].text(cx).trim().to_string();
                if !id.is_empty() && !form.models.contains(&id) {
                    if !form.manual_models.contains(&id) {
                        form.manual_models.push(id.clone());
                    }
                    form.models.push(id);
                }
                set("new_model", String::new(), window, cx);
            }
        }
        Ok(())
    }
}
