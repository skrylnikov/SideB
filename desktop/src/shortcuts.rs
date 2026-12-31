use super::*;
impl Desktop {
    pub fn register_keys(cx: &mut Context<Self>) {
        let view = cx.weak_entity();
        cx.intercept_keystrokes(move |event, w, cx| {
            let _ = view.update(cx, |v, cx| {
                if v.shortcut(&event.keystroke, w, cx) {
                    cx.stop_propagation()
                }
            });
        })
        .detach();
    }
    pub fn shortcut(&mut self, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.session.is_none() {
            return false;
        }
        let m = key.modifiers;
        if key.key == "escape" && self.drag.is_some() {
            self.cancel_seek();
            if self.drag.is_none() {
                cx.notify();
                return true;
            }
        }
        if m.alt || m.control || m.shift {
            return false;
        }
        let editing = [&self.search, &self.list_name, &self.query, &self.secret]
            .iter()
            .any(|field| field.read(cx).focus_handle(cx).is_focused(w));
        let compact = Self::compact(w.viewport_size());
        match (m.platform, key.key.as_str()) {
            (true, "f") if !compact => {
                if self.manager.page.is_some() {
                    self.show_page(management::Page::Search, w, cx);
                    self.query.update(cx, |field, cx| field.focus(w, cx));
                    return true;
                }
                self.search.update(cx, |input, cx| input.focus(w, cx));
            }
            (true, "j") if !w.is_fullscreen() => self.toggle_mini(w, cx),
            (false, "escape") if editing => w.blur(cx),
            _ if editing => return false,
            (false, "escape") if self.manager.page.is_some() => self.close_page(w, cx),
            (false, "space") => self.toggle_play(cx),
            (true, "right") => self.step(1, cx),
            (true, "left") => self.step(-1, cx),
            (false, "left" | "right") if self.current.is_some() => {
                self.seek_to(self.elapsed + if key.key == "right" { 10. } else { -10. })
            }
            (false, "up" | "down") => {
                let delta = if key.key == "up" { 5 } else { -5 };
                self.sound
                    .set_volume(self.sound.level().saturating_add_signed(delta));
                self.save_sound(cx);
            }
            (false, "m") => {
                self.sound.toggle_mute();
                self.save_sound(cx);
            }
            (false, "escape") if !compact && self.lib.detail.is_some() => self.back(w, cx),
            _ => return false,
        }
        cx.notify();
        true
    }
}
