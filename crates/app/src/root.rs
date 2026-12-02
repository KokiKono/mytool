//! ウィンドウの一番外の画面。`MYTOOL_SCREEN` で選んだ画面を、型の違いを気にせず同じウィンドウに載せる。

use gpui::{AnyView, Context, IntoElement, Render, Window};

pub struct Root(pub AnyView);

impl Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.0.clone()
    }
}
