//! Menus, short messages and questions.
use crate::app::App;
use crate::ui::{Ask, Choice, MenuItem, Popup, Toast};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub type Act = Rc<dyn Fn(&Rc<App>)>;
pub struct Line {
    pub item: MenuItem,
    pub act: Act,
}
pub fn line(text: impl Into<String>, icon: Image, act: impl Fn(&Rc<App>) + 'static) -> Line {
    Line { item: MenuItem { text: text.into().into(), icon, ..Default::default() }, act: Rc::new(act) }
}
impl Line {
    pub fn on(mut self, on: bool) -> Self {
        self.item.on = on;
        self
    }
    pub fn off(mut self, off: bool) -> Self {
        self.item.off = off;
        self
    }
    pub fn bad(mut self) -> Self {
        self.item.bad = true;
        self
    }
    /// A thin line above it.
    pub fn apart(mut self) -> Self {
        self.item.line = true;
        self
    }
    pub fn hint(mut self, h: &str) -> Self {
        self.item.hint = h.into();
        self
    }
}

/// What the user answered.
#[derive(Default, Clone)]
pub struct Answer {
    pub value: String,
    pub value_2: String,
    pub choices: Vec<usize>,
}
pub struct Question {
    pub title: String,
    pub text: String,
    pub ok: String,
    pub danger: bool,
    pub field: Option<(String, String)>,
    pub field_2: Option<String>,
    pub secret: bool,
    pub choices: Vec<(String, bool)>,
    /// Several choices, or only one (which answers at once).
    pub many: bool,
}
impl Question {
    pub fn new(title: impl Into<String>, text: impl Into<String>, ok: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            text: text.into(),
            ok: ok.into(),
            danger: false,
            field: None,
            field_2: None,
            secret: false,
            choices: Vec::new(),
            many: false,
        }
    }
}
/// Err keeps the question open and shows why.
type Then = Rc<dyn Fn(&Rc<App>, Answer) -> Result<(), String>>;

#[derive(Default)]
pub struct Popups {
    menu: RefCell<Vec<Act>>,
    ask: RefCell<Option<(Then, bool)>>,
    toast: RefCell<Option<Act>>,
    timer: slint::Timer,
}

impl App {
    /// Opens where the interface last placed it.
    pub fn menu(&self, title: &str, lines: Vec<Line>) {
        if lines.is_empty() {
            return;
        }
        let p = self.ui.global::<Popup>();
        let (items, acts): (Vec<_>, Vec<_>) = lines.into_iter().map(|l| (l.item, l.act)).unzip();
        *self.popups.menu.borrow_mut() = acts;
        p.set_title(title.into());
        p.set_at(-1);
        p.set_items(ModelRc::new(VecModel::from(items)));
        p.set_times(p.get_times() + 1);
        p.set_open(true);
    }
    pub fn menu_at(&self, x: f32, y: f32, title: &str, lines: Vec<Line>) {
        let p = self.ui.global::<Popup>();
        p.set_x(x);
        p.set_y(y);
        self.menu(title, lines);
    }

    pub fn toast(&self, text: impl Into<String>) {
        self.show_toast(text.into(), "", None);
    }
    pub fn toast_with(&self, text: impl Into<String>, button: &str, act: impl Fn(&Rc<App>) + 'static) {
        self.show_toast(text.into(), button, Some(Rc::new(act)));
    }
    fn show_toast(&self, text: String, button: &str, act: Option<Act>) {
        let t = self.ui.global::<Toast>();
        t.set_text(text.into());
        t.set_button(button.into());
        t.set_on(true);
        let long = act.is_some();
        *self.popups.toast.borrow_mut() = act;
        let ui = self.ui.as_weak();
        self.popups.timer.start(
            slint::TimerMode::SingleShot,
            Duration::from_millis(if long { 6000 } else { 3600 }),
            move || {
                if let Some(u) = ui.upgrade() {
                    u.global::<Toast>().set_on(false);
                }
            },
        );
    }

    pub fn ask(&self, q: Question, then: impl Fn(&Rc<App>, Answer) -> Result<(), String> + 'static) {
        let a = self.ui.global::<Ask>();
        a.set_title(q.title.into());
        a.set_text(q.text.into());
        a.set_ok(q.ok.into());
        a.set_danger(q.danger);
        a.set_error("".into());
        a.set_secret(q.secret);
        a.set_field(q.field.is_some());
        let (hint, value) = q.field.unwrap_or_default();
        a.set_hint(hint.into());
        a.set_value(value.into());
        a.set_field_2(q.field_2.is_some());
        a.set_hint_2(q.field_2.unwrap_or_default().into());
        a.set_value_2("".into());
        a.set_choices(ModelRc::new(VecModel::from_iter(
            q.choices.into_iter().map(|(t, on)| Choice { text: t.into(), on }),
        )));
        *self.popups.ask.borrow_mut() = Some((Rc::new(then), q.many));
        a.set_open(true);
    }

    pub fn wire_popups(self: &Rc<Self>) {
        let p = self.ui.global::<Popup>();
        let me = Rc::downgrade(self);
        p.on_chosen(move |i| {
            let Some(a) = me.upgrade() else { return };
            a.ui.invoke_focus_page();
            let act = a.popups.menu.borrow().get(i as usize).cloned();
            if let Some(f) = act {
                f(&a);
            }
        });
        let me = Rc::downgrade(self);
        p.on_closed(move || {
            if let Some(a) = me.upgrade() {
                a.ui.invoke_focus_page();
            }
        });
        let me = Rc::downgrade(self);
        self.ui.global::<Toast>().on_clicked(move || {
            let Some(a) = me.upgrade() else { return };
            a.ui.global::<Toast>().set_on(false);
            let act = a.popups.toast.borrow_mut().take();
            if let Some(f) = act {
                f(&a);
            }
        });
        let q = self.ui.global::<Ask>();
        let me = Rc::downgrade(self);
        q.on_answer(move |yes| {
            if let Some(a) = me.upgrade() {
                a.answered(yes);
            }
        });
        let me = Rc::downgrade(self);
        q.on_choose(move |i| {
            let Some(a) = me.upgrade() else { return };
            let q = a.ui.global::<Ask>();
            let many = a.popups.ask.borrow().as_ref().is_some_and(|x| x.1);
            let m = q.get_choices();
            for n in 0..m.row_count() {
                let Some(mut c) = m.row_data(n) else { continue };
                let on = if n == i as usize { !many || !c.on } else { many && c.on };
                if on != c.on {
                    c.on = on;
                    m.set_row_data(n, c);
                }
            }
            if !many && q.get_ok().is_empty() {
                a.answered(true);
            }
        });
        let ui = self.ui.as_weak();
        q.on_edited(move || {
            if let Some(u) = ui.upgrade() {
                u.global::<Ask>().set_error("".into());
            }
        });
    }

    pub fn answered(self: &Rc<Self>, yes: bool) {
        let q = self.ui.global::<Ask>();
        let Some((then, many)) = self.popups.ask.borrow_mut().take() else { return };
        if yes {
            let m = q.get_choices();
            let choices = m.iter().enumerate().filter(|(_, c)| c.on).map(|(i, _)| i).collect();
            let answer = Answer {
                value: q.get_value().trim().to_string(),
                value_2: q.get_value_2().trim().to_string(),
                choices,
            };
            // Closed first: the answer may open the next question.
            q.set_open(false);
            if let Err(why) = then(self, answer) {
                q.set_error(why.into());
                *self.popups.ask.borrow_mut() = Some((then, many));
                q.set_open(true);
                return;
            }
        }
        if self.popups.ask.borrow().is_none() {
            q.set_open(false);
            q.set_value("".into());
            q.set_value_2("".into());
            self.ui.invoke_focus_page();
        }
    }
}
