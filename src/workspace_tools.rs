//! Shared first-run and command-palette review, independent of the installer.
use super::*;
use crate::tool_setup::{self, Entry, LOCAL};
struct Review {
    workspace: WeakEntity<Workspace>,
    rows: Option<Vec<Entry>>,
    tour: bool,
}

impl Workspace {
    pub(super) fn review_tools(&mut self, tour: bool, window: &mut Window, cx: &mut Context<Self>) {
        let workspace = cx.weak_entity();
        let view = cx.new(|cx: &mut Context<Review>| {
            let scan = cx.background_spawn(async { tool_setup::scan() });
            cx.spawn(async move |this, cx| {
                let rows = scan.await;
                let _ = this.update(cx, move |this, cx| {
                    this.rows = Some(rows);
                    cx.notify();
                });
            })
            .detach();
            Review {
                workspace,
                rows: None,
                tour,
            }
        });
        window.open_dialog(cx, move |dialog, window, _| {
            dialog
                .title("Development tools")
                .w((window.viewport_size().width - px(48.)).min(px(740.)))
                .child(view.clone())
        });
    }
}

impl Render for Review {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let Some(rows) = &self.rows else {
            return div()
                .p_4()
                .child("Checking local commands…")
                .into_any_element();
        };
        let found = rows.iter().filter(|r| r.present).count();
        let height = (window.viewport_size().height - px(380.)).clamp(px(110.), px(368.));
        v_flex().gap_3().child(div().text_sm().child(format!("{found} of {} commands found on PATH. Editing works without these tools.", rows.len())))
        .child(div().text_sm().text_color(theme.muted_foreground).child("Install or update all uses the latest available packages in the listed channels. This changes shared tools and may take several GB. System and separate setup entries are excluded."))
        .child(div().id("tools-review-scroll").max_h(height).overflow_y_scroll().children(rows.iter().map(|r|{
            h_flex().gap_2().py_1().border_b_1().border_color(theme.border).text_sm()
            .child(div().w(px(88.)).flex_none().text_color(if r.present{theme.foreground}else{theme.muted_foreground}).child(if r.present{"Found"}else{"Missing"}))
            .child(div().flex_1().min_w_0().child(r.command))
            .child(div().flex_1().min_w_0().text_color(theme.muted_foreground).child(r.source(LOCAL)))
        })))
        .child(div().text_xs().text_color(theme.muted_foreground).child("Follow the prompts in the local terminal. Reopen this list from the command palette with Review Development Tools."))
        .child(h_flex().gap_2().justify_end()
            .child(Button::new("tools-skip").label(if self.tour {"Continue to tour"} else {"Close"}).on_click(|_,window,cx|window.close_dialog(cx)))
            .child(Button::new("tools-apply").primary().label("Install or update all").on_click(cx.listener(|this,_,window,cx| {
                let (Some(workspace),Some(rows))=(this.workspace.upgrade(),this.rows.take()) else {return};
                let Some(home)=dirs::home_dir().filter(|d|d.is_dir()) else {this.rows=Some(rows);window.push_notification(Notification::warning("Home folder is unavailable."),cx);return};
                let script=tool_setup::script(LOCAL,&rows);
                window.close_dialog(cx);
                if this.tour {window.close_dialog(cx);}
                workspace.update(cx,|ws,cx| {
                    ws.bottom_tab=BottomTab::Terminal;
                    ws.spawn_local_terminal(Some(home),true,Some(script),window,cx);
                });
            }))))
        .into_any_element()
    }
}
