//! Which model is used, where it is, and the key for it.
use std::collections::BTreeMap;

use cmdr_ai::{Address, Client, Error, Provider, Reach, Secret, Service, Stored};
use gpui::{
    AnyElement, App, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Role, Window, div, prelude::*, px,
};

use crate::app::Commander;
use crate::i18n::{Lang, lang, pick, t};
use crate::matching::fuzzy;
use crate::state::ai::{AiSettings, Place, Purpose, error_text, provider_key, provider_name, reach_text};
use crate::theme::theme;
use crate::ui::input::TextInput;
use crate::ui::modal::{Frame, Modal};
use crate::ui::picker::{PickItem, Picker};
use crate::ui::widgets::{Kind, Press, button, checkbox, field};

/// Places in `focus`.
const ENABLED: usize = 0;
const OFFLINE: usize = 1;
const PROVIDER: usize = 2;
const DELETE: usize = 5;
const MODELS: usize = 6;
const SAVE: usize = 7;
const CANCEL: usize = 8;

pub struct AiSettingsDialog {
    purpose: Purpose,
    /// As they were.
    settings: AiSettings,
    enabled: bool,
    offline: bool,
    provider: Provider,
    models: BTreeMap<String, String>,
    address: Entity<TextInput>,
    key: Entity<TextInput>,
    model: Entity<TextInput>,
    /// The key that is there already. None while looking.
    stored: Option<Option<Stored>>,
    busy: bool,
    message: Option<(String, bool)>,
    focus: [FocusHandle; 9],
}

impl AiSettingsDialog {
    /// `settings` and not the app, which cannot be read while it opens a dialog.
    pub fn new(settings: &AiSettings, purpose: Purpose, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let place = settings.place(purpose);
        let address = place.address.clone();
        let model = place.model().to_string();
        let field = |label: &'static str, text: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| {
                let mut input = TextInput::new(label, "", window, cx);
                input.set_text(&text, text.len()..text.len(), cx);
                input
            })
        };
        let this = Self {
            purpose,
            settings: settings.clone(),
            enabled: settings.enabled,
            offline: settings.offline,
            provider: place.provider,
            models: place.models.clone(),
            address: field("ai.address", address, window, cx),
            key: cx.new(|cx| TextInput::new("ai.key", "", window, cx).masked()),
            model: field("ai.model", model, window, cx),
            stored: None,
            busy: false,
            message: None,
            focus: std::array::from_fn(|_| cx.focus_handle()),
        };
        cx.defer_in(window, |this, _, cx| this.look_up_key(cx));
        // The address decides which key belongs to it.
        let input = this.address.read(cx).focus.clone();
        cx.on_blur(&input, window, |this, _, cx| this.look_up_key(cx)).detach();
        this
    }

    fn parsed(&self, cx: &App) -> Result<Address, Error> {
        if self.provider == Provider::Compatible {
            Address::parse(self.address.read(cx).text())
        } else {
            Address::parse(self.provider.default_address())
        }
    }

    fn look_up_key(&mut self, cx: &mut Context<Self>) {
        self.stored = None;
        cx.notify();
        let Ok(address) = self.parsed(cx) else {
            self.stored = Some(None);
            return;
        };
        let keys = Commander::handle(cx).read(cx).keys.clone();
        let origin = address.origin().to_string();
        let looked = origin.clone();
        let found = cx.background_spawn(async move { keys.get(&looked).map(|(_, stored)| stored) });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            this.update(cx, |this, cx| {
                if this.parsed(cx).is_ok_and(|now| now.origin() == origin) {
                    this.stored = Some(found);
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    fn choose(&mut self, provider: Provider, cx: &mut Context<Self>) {
        let typed = self.model.read(cx).text().trim().to_string();
        self.models.insert(provider_key(self.provider).into(), typed);
        self.provider = provider;
        let model = self.models.get(provider_key(provider)).cloned().unwrap_or_default();
        self.model.update(cx, |input, cx| input.set_text(&model, model.len()..model.len(), cx));
        // A key typed for one provider must not go to another.
        self.key.update(cx, |input, cx| input.set_text("", 0..0, cx));
        self.message = None;
        self.look_up_key(cx);
    }

    /// The key that was typed, None if the field is empty.
    fn typed_key(&self, cx: &App) -> Result<Option<Secret>, String> {
        let input = self.key.read(cx);
        if input.text().trim().is_empty() {
            return Ok(None);
        }
        let text = "API 키에 쓸 수 없는 문자가 있습니다.";
        Secret::new(input.text()).map(Some).ok_or_else(|| pick(text, "The API key has characters that cannot be in a key.").into())
    }

    fn fail(&mut self, text: String, cx: &mut Context<Self>) {
        self.message = Some((text, true));
        cx.notify();
    }

    /// Asks for the list of models, which also shows whether address and key work.
    fn fetch(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = match self.typed_key(cx) {
            Ok(typed) => typed,
            Err(e) => return self.fail(e, cx),
        };
        let address = match self.parsed(cx) {
            Ok(address) => address,
            Err(e) => return self.fail(error_text(&e), cx),
        };
        self.busy = true;
        self.message = Some((pick("모델 목록을 가져오는 중", "Getting the list of models").into(), false));
        cx.notify();
        let keys = Commander::handle(cx).read(cx).keys.clone();
        let client = Client { offline: self.offline };
        let service = Service { provider: self.provider, address, model: String::new() };
        let asked = service.clone();
        let found = cx.background_spawn(async move {
            let key = typed.or_else(|| Some(keys.get(asked.address.origin())?.0));
            client.models(&asked, key.as_ref())
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = found.await;
            this.update_in(cx, |this, window, cx| {
                this.busy = false;
                cx.notify();
                if this.provider != service.provider || this.parsed(cx) != Ok(service.address) {
                    this.message = None;
                    return;
                }
                match found {
                    Ok(models) if !models.is_empty() => {
                        let text = match lang() {
                            Lang::Ko => format!("연결되었습니다. 모델 {}개를 쓸 수 있습니다.", models.len()),
                            Lang::En => format!("Connected. {} models are available.", models.len()),
                        };
                        this.message = Some((text, false));
                        this.pick_model(models, window, cx);
                    }
                    Ok(_) => {
                        let text = "연결되었지만 쓸 수 있는 모델이 없습니다. 서버에 모델을 먼저 설치하세요.";
                        this.fail(pick(text, "Connected, but the server has no model. Install one there first.").into(), cx);
                    }
                    Err(e) => this.fail(error_text(&e), cx),
                }
            })
            .ok();
        })
        .detach();
    }

    fn pick_model(&mut self, models: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.model.clone();
        let now = input.read(cx).text().to_string();
        let app = Commander::handle(cx);
        window.defer(cx, move |window, cx| {
            app.update(cx, |app, cx| {
                app.open_modal(window, cx, |window, cx| {
                    let search = move |query: &str| {
                        let hits = models.iter().filter(|id| query.is_empty() || fuzzy(query, id).is_some());
                        hits.map(|id| PickItem { id: id.clone(), label: id.clone().into(), hint: "".into() }).collect()
                    };
                    let take = move |id: &str, _: &mut Commander, _: &mut Window, cx: &mut Context<Commander>| {
                        input.update(cx, |input, cx| input.set_text(id, id.len()..id.len(), cx));
                    };
                    Picker::new(pick("모델 선택", "Choose a model"), "ai.modelSearch", search, take, window, cx).at(&now)
                });
            });
        });
    }

    fn delete_key(&mut self, cx: &mut Context<Self>) {
        let Ok(address) = self.parsed(cx) else { return };
        let keys = Commander::handle(cx).read(cx).keys.clone();
        let gone = cx.background_spawn(async move { keys.remove(address.origin()) });
        cx.spawn(async move |this, cx| {
            let gone = gone.await;
            this.update(cx, |this, cx| {
                this.message = Some(if gone {
                    (pick("저장된 API 키를 지웠습니다.", "The saved API key was deleted.").into(), false)
                } else {
                    let text = "API 키를 지우지 못했습니다. 시스템의 자격 증명 관리에서 지우세요.";
                    (pick(text, "The key could not be deleted. Delete it in the credential store of the system.").into(), true)
                });
                this.look_up_key(cx);
            })
            .ok();
        })
        .detach();
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let mut models = self.models.clone();
        models.insert(provider_key(self.provider).into(), self.model.read(cx).text().trim().into());
        models.retain(|_, model| !model.is_empty());
        let mut settings = AiSettings { enabled: self.enabled, offline: self.offline, ..self.settings.clone() };
        let address = self.address.read(cx).text().trim().into();
        *settings.place_mut(self.purpose) = Place { provider: self.provider, address, models };
        // The other dialog is where AI is turned on.
        let used = self.enabled || self.purpose == Purpose::Embedding;
        let typed = match self.typed_key(cx) {
            Ok(typed) => typed,
            Err(e) => return self.fail(e, cx),
        };
        let address = self.parsed(cx).and_then(|address| {
            address.check(used && self.offline, typed.is_some())?;
            Ok(address)
        });
        let problem = match (&address, settings.service(self.purpose)) {
            (Err(e), _) if used || typed.is_some() => Some(e.clone()),
            (_, Err(e)) if used => Some(e),
            _ if used && self.provider != Provider::Compatible && typed.is_none() && self.stored == Some(None) => {
                Some(Error::NoKey)
            }
            _ => None,
        };
        if let Some(e) = problem {
            return self.fail(error_text(&e), cx);
        }
        self.busy = true;
        let app = Commander::handle(cx);
        let keys = app.read(cx).keys.clone();
        let kept = cx.background_spawn(async move {
            let (key, address) = (typed?, address.ok()?);
            Some(keys.set(address.origin(), &key))
        });
        cx.spawn_in(window, async move |this, cx| {
            let kept = kept.await;
            app.update(cx, |app, cx| {
                let on = settings.enabled;
                app.ai = settings;
                app.tell_agents_offline(cx);
                cx.notify();
                let text = match kept {
                    Some(Stored::Session) => pick(
                        "API 키는 앱을 닫을 때까지만 유지됩니다 (시스템 저장소 사용 불가).",
                        "The API key lasts until the app closes (no credential store).",
                    ),
                    _ if on => pick("저장했습니다. AI 기능이 켜져 있습니다.", "Saved. AI is on."),
                    _ => pick("저장했습니다. AI 기능은 꺼져 있습니다.", "Saved. AI is off."),
                };
                app.say(text, false, cx);
            });
            this.update(cx, |_, cx| cx.emit(DismissEvent)).ok();
        })
        .detach();
        cx.notify();
    }

    fn key_state(&self) -> &'static str {
        match self.stored {
            None => pick("저장된 키를 확인하는 중", "Looking for a saved key"),
            Some(Some(Stored::System)) => pick(
                "저장된 키가 있습니다 (시스템 자격 증명 저장소). 바꿀 때만 입력하세요.",
                "A key is saved in the credential store of the system. Type only to replace it.",
            ),
            Some(Some(Stored::Session)) => pick(
                "앱을 닫을 때까지 유지되는 키가 있습니다. 바꿀 때만 입력하세요.",
                "There is a key until the app closes. Type only to replace it.",
            ),
            Some(None) if self.provider == Provider::Compatible => {
                pick("저장된 키가 없습니다. 서버가 요구할 때만 입력하세요.", "No key is saved. Needed only if the server asks for one.")
            }
            Some(None) => pick(
                "저장된 키가 없습니다. 입력한 키는 시스템 자격 증명 저장소에 저장합니다.",
                "No key is saved. A key you type is kept in the credential store of the system.",
            ),
        }
    }
}

impl EventEmitter<DismissEvent> for AiSettingsDialog {}

impl Modal for AiSettingsDialog {
    fn frame(&self, _: &App) -> Frame {
        let title = match self.purpose {
            Purpose::Chat => pick("AI 연결 설정", "AI connection settings"),
            Purpose::Embedding => pick("뜻으로 찾기 연결 설정", "Connection for finding by meaning"),
        };
        Frame::new(title).width(600.)
    }

    fn initial_focus(&self, _: &App) -> Option<FocusHandle> {
        let chosen = self.purpose.providers().iter().position(|p| *p == self.provider).unwrap_or_default();
        let first = if self.purpose == Purpose::Chat { ENABLED } else { PROVIDER + chosen };
        Some(self.focus[first].clone())
    }

    fn stops(&self, cx: &App) -> Vec<FocusHandle> {
        let first = if self.purpose == Purpose::Chat { ENABLED } else { PROVIDER };
        let mut stops: Vec<_> = self.focus[first..PROVIDER + self.purpose.providers().len()].to_vec();
        if self.provider == Provider::Compatible {
            stops.push(self.address.read(cx).focus.clone());
        }
        stops.push(self.key.read(cx).focus.clone());
        if matches!(self.stored, Some(Some(_))) {
            stops.push(self.focus[DELETE].clone());
        }
        stops.push(self.model.read(cx).focus.clone());
        if !self.busy {
            stops.extend([self.focus[MODELS].clone(), self.focus[SAVE].clone()]);
        }
        stops.push(self.focus[CANCEL].clone());
        stops
    }

    fn body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = theme();
        let row = |name: String, content: AnyElement| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_none().w(px(90.)).text_color(c.dim).child(name))
                .child(content)
        };
        let small = |text: String| div().pl(px(100.)).text_size(px(12.)).text_color(c.dim).child(text);
        let enabled = cx.listener(|this, _: &Press, _, cx| {
            this.enabled = !this.enabled;
            cx.notify();
        });
        let offline = cx.listener(|this, _: &Press, _, cx| {
            this.offline = !this.offline;
            cx.notify();
        });
        let providers = self.purpose.providers().iter().copied().enumerate().map(|(i, provider)| {
            let on = self.provider == provider;
            let kind = if on { Kind::Primary } else { Kind::Normal };
            let choose = cx.listener(move |this, _: &Press, _, cx| this.choose(provider, cx));
            button(provider_key(provider), provider_name(provider), kind, false, &self.focus[PROVIDER + i], choose)
                .role(Role::RadioButton)
                .aria_selected(on)
        });
        let providers = div()
            .id("providers")
            .role(Role::RadioGroup)
            .aria_label(pick("제공자", "Provider"))
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .children(providers)
            .into_any_element();
        let fixed = self.provider != Provider::Compatible;
        let address = if fixed {
            div().child(self.provider.default_address()).into_any_element()
        } else {
            field(&self.address, window, cx).flex_1().into_any_element()
        };
        let reach = self.parsed(cx).map(|address| address.reach);
        let reach = match reach {
            Ok(Reach::ThisComputer) => pick("이 컴퓨터의 서버입니다. 내용이 밖으로 나가지 않습니다.", "On this computer. Nothing leaves it.").to_string(),
            Ok(reach) => match lang() {
                Lang::Ko => format!("위치: {}. 보내기 전에 매번 내용을 보여 주고 확인을 받습니다.", reach_text(reach)),
                Lang::En => format!("Where: {}. Every request is shown to you before it is sent.", reach_text(reach)),
            },
            Err(e) => error_text(&e),
        };
        let delete = cx.listener(|this, _: &Press, _, cx| this.delete_key(cx));
        let key = div()
            .flex()
            .flex_1()
            .gap(px(6.))
            .child(field(&self.key, window, cx).flex_1())
            .when(matches!(self.stored, Some(Some(_))), |el| {
                el.child(button("delete-key", pick("키 삭제", "Delete key"), Kind::Normal, false, &self.focus[DELETE], delete))
            });
        let fetch = cx.listener(|this, _: &Press, window, cx| this.fetch(window, cx));
        let label = pick("연결 확인 및 모델 선택", "Connect and choose");
        let model = div()
            .flex()
            .flex_1()
            .gap(px(6.))
            .child(field(&self.model, window, cx).flex_1())
            .child(button("models", label, Kind::Normal, self.busy, &self.focus[MODELS], fetch));
        let (message, bad) = self.message.clone().unwrap_or_default();
        div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .when(self.purpose == Purpose::Chat, |el| {
                let label = pick("오프라인 모드: 이 컴퓨터의 서버에만 연결", "Offline mode: connect only to servers on this computer");
                el.child(checkbox("enabled", pick("AI 기능 사용", "Use AI"), self.enabled, &self.focus[ENABLED], enabled))
                    .child(checkbox("offline", label, self.offline, &self.focus[OFFLINE], offline))
            })
            .when(self.purpose == Purpose::Embedding, |el| {
                let text = pick(
                    "문서와 질문을 숫자로 바꾸는 임베딩 모델을 고릅니다. 모델을 바꾸면 문서를 다시 보내야 합니다.",
                    "Choose an embedding model, which turns documents and questions into numbers. Another model needs all documents again.",
                );
                el.child(div().text_color(c.dim).child(text))
            })
            .child(row(pick("제공자", "Provider").into(), providers))
            .child(row(t("ai.address"), address))
            .child(small(reach))
            .child(row(t("ai.key"), key.into_any_element()))
            .child(small(self.key_state().into()))
            .child(row(t("ai.model"), model.into_any_element()))
            .child(div().min_h(px(36.)).text_color(if bad { c.bad } else { c.dim }).child(message))
            .into_any_element()
    }

    fn footer(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let save = cx.listener(|this, _: &Press, window, cx| this.save(window, cx));
        let cancel = cx.listener(|_, _: &Press, _, cx| cx.emit(DismissEvent));
        let row = div()
            .flex()
            .gap(px(8.))
            .child(button("save", pick("저장", "Save"), Kind::Primary, self.busy, &self.focus[SAVE], save))
            .child(button("cancel", t("btn.cancel"), Kind::Normal, false, &self.focus[CANCEL], cancel));
        Some(row.into_any_element())
    }
}
