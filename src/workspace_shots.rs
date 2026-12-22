//! `qstar --screenshots`: sets up the scenes shown in the README on a small
//! demo project and asks `script/screenshots.sh` to capture QStar's window
//! for each (the command in QSTAR_SHOT_CMD, given the scene's name). The
//! pictures are of the real app, made the same way every time.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::{Workspace, nav_glue::ShowSubtypes};

const MAIN_RS: &str = r#"mod stock;

use stock::{Item, Shelf};

fn main() {
    let mut shelf = Shelf::new("Front room");
    shelf.add(Item::new("Notebook", 12, 3.50));
    shelf.add(Item::new("Pencil", 4, 0.80));
    shelf.add(Item::new("Stapler", 1, 9.99));

    for item in shelf.running_low(5) {
        println!("low: {} ({} left)", item.name, item.count);
    }
    println!("{} is worth ${:.2}", shelf.name, shelf.value());
}
"#;

const STOCK_RS: &str = r#"//! What's on a shelf, and what's running low.

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub name: String,
    pub count: u32,
    pub price: f64,
}

impl Item {
    pub fn new(name: &str, count: u32, price: f64) -> Self {
        Self { name: name.to_string(), count, price }
    }

    /// What this many are worth together.
    pub fn value(&self) -> f64 {
        self.count as f64 * self.price
    }
}

pub struct Shelf {
    pub name: String,
    items: Vec<Item>,
}

impl Shelf {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_string(), items: Vec::new() }
    }

    /// Adds to the count when the item is already on the shelf.
    pub fn add(&mut self, item: Item) {
        match self.items.iter_mut().find(|i| i.name == item.name) {
            Some(existing) => existing.count += item.count,
            None => self.items.push(item),
        }
    }

    pub fn running_low(&self, below: u32) -> impl Iterator<Item = &Item> {
        self.items.iter().filter(move |i| i.count < below)
    }

    pub fn value(&self) -> f64 {
        self.items.iter().map(Item::value).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adding_the_same_item_adds_up() {
        let mut shelf = Shelf::new("test");
        shelf.add(Item::new("Pen", 2, 1.0));
        shelf.add(Item::new("Pen", 3, 1.0));
        assert_eq!(shelf.value(), 5.0);
    }
}
"#;

const SHAPES_CPP: &str = r#"// Label printer shapes.

struct Shape {
    virtual double area() const = 0;
    virtual ~Shape() = default;
};

struct Square : Shape {
    double side = 1;
    double area() const override { return side * side; }
};

struct Circle : Shape {
    double radius = 1;
    double area() const override { return 3.14159265 * radius * radius; }
};

struct Label : Square {
    const char *text = "";
};
"#;

impl Workspace {
    pub(super) fn screenshots(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::util::Canonical as _;
        let base = std::env::temp_dir().join("inventory");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(base.join("src")).unwrap();
        std::fs::create_dir_all(base.join("native")).unwrap();
        let dir = base.canon().unwrap();
        std::fs::write(dir.join("Cargo.toml"), "[package]\nname = \"inventory\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        std::fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        std::fs::write(dir.join("src/main.rs"), MAIN_RS).unwrap();
        std::fs::write(dir.join("src/stock.rs"), STOCK_RS).unwrap();
        std::fs::write(dir.join("native/shapes.cpp"), SHAPES_CPP).unwrap();
        let git = |args: &[&str]| {
            let _ = crate::git::run(&dir, args);
        };
        git(&["init", "-q"]);
        git(&["config", "user.name", "QStar Demo"]);
        git(&["config", "user.email", "demo@example.com"]);
        git(&["add", "."]);
        git(&["commit", "-qm", "Shelves and items"]);
        // An uncommitted change, for the change peek.
        std::fs::write(dir.join("src/stock.rs"), STOCK_RS.replace("self.count as f64 * self.price", "f64::from(self.count) * self.price")).unwrap();
        window.resize(size(px(1440.), px(900.)));
        self.set_root(Some(dir.clone()), window, cx);

        cx.spawn_in(window, async move |this, cx| {
            let wait = |ms: u64| smol::Timer::after(Duration::from_millis(ms));
            async fn until(this: &WeakEntity<Workspace>, cx: &mut AsyncWindowContext, secs: u64, f: impl Fn(&Workspace, &App) -> bool) -> bool {
                let started = Instant::now();
                while started.elapsed() < Duration::from_secs(secs) {
                    if this.update(cx, |w, cx| f(w, cx)).unwrap_or(false) {
                        return true;
                    }
                    smol::Timer::after(Duration::from_millis(100)).await;
                }
                false
            }
            let key = |cx: &mut AsyncWindowContext, k: &'static str| {
                if let Ok(k) = Keystroke::parse(k) {
                    let _ = cx.update(|window, cx| window.dispatch_keystroke(k, cx));
                }
            };
            // Ask the script to capture the window, and wait until it has.
            async fn shoot(name: &'static str) {
                let Ok(cmd) = std::env::var("QSTAR_SHOT_CMD") else { return };
                let _ = smol::unblock(move || std::process::Command::new("/bin/sh")
                        .args(["-c", &format!("{cmd} \"$1\""), "sh", name])
                        .env("QSTAR_PID", std::process::id().to_string())
                        .status()).await;
            }
            let open_at = |cx: &mut AsyncWindowContext, path: std::path::PathBuf, at: usize| {
                let _ = this.update_in(cx, |w, window, cx| {
                    w.open_path(path, window, cx);
                    if let Some(ix) = w.active {
                        let id = w.buffers[ix].id;
                        w.keep_tab(id, cx);
                    }
                    if let Some(e) = w.active_editor() {
                        e.update(cx, |e, cx| {
                            e.set_selected_range(at..at, cx);
                            e.focus(window, cx);
                        });
                    }
                });
            };
            let tokens = |w: &Workspace, cx: &App| w.active_editor().is_some_and(|e| e.read(cx).semantic_token_count() > 20);

            // 1. The editor: Rust with rust-analyzer's colors, the Explorer,
            //    and the program's output in the terminal.
            open_at(cx, dir.join("src/stock.rs"), 0);
            wait(300).await;
            open_at(cx, dir.join("src/main.rs"), MAIN_RS.find("running_low").unwrap() + 3);
            let term = this.update_in(cx, |w, window, cx| w.new_terminal(None, window, cx)).ok();
            wait(1500).await;
            if let Some(term) = &term {
                let _ = cx.update(|_, cx| term.update(cx, |t, _| t.run("cargo run -q", true)));
            }
            let _ = until(&this, cx, 180, |w, cx| tokens(w, cx) && term.as_ref().is_some_and(|t| t.read(cx).text().contains("is worth"))).await;
            open_at(cx, dir.join("src/main.rs"), MAIN_RS.find("running_low").unwrap() + 3);
            wait(1500).await;
            shoot("editor").await;

            // 2. Find in the terminal.
            if let Some(term) = &term {
                let _ = cx.update(|window, cx| term.read(cx).focus_handle(cx).focus(window, cx));
                key(cx, if crate::util::MAC { "cmd-f" } else { "ctrl-shift-f" });
                wait(300).await;
                for k in ["l", "o", "w"] {
                    key(cx, k);
                }
                wait(800).await;
                shoot("terminal-find").await;
                key(cx, "escape");
                wait(300).await;
            }

            // 3. Type hierarchy from clangd: what extends Shape.
            open_at(cx, dir.join("native/shapes.cpp"), SHAPES_CPP.find("struct Shape").unwrap() + 8);
            let _ = until(&this, cx, 60, |w, _| w.active.is_some_and(|ix| w.buffers[ix].doc.is_some())).await;
            for _ in 0..30 {
                let _ = cx.update(|window, cx| window.dispatch_action(Box::new(ShowSubtypes), cx));
                if until(&this, cx, 4, |w, cx| w.palette.as_ref().is_some_and(|p| p.read(cx).prompt_labels().len() >= 2)).await {
                    break;
                }
                let _ = this.update_in(cx, |w, window, cx| w.close_palette(window, cx));
                wait(700).await;
            }
            wait(600).await;
            shoot("type-hierarchy").await;
            let _ = this.update_in(cx, |w, window, cx| w.close_palette(window, cx));

            // 4. The change peek, with Stage.
            let low = STOCK_RS.find("self.count as f64").unwrap();
            open_at(cx, dir.join("src/stock.rs"), low);
            wait(800).await;
            // 0-based line of the change.
            let line = STOCK_RS[..low].matches('\n').count();
            let _ = this.update_in(cx, |w, window, cx| w.go_to(line as u32 + 1, 1, window, cx));
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(10) {
                let shown = this
                    .update_in(cx, |w, window, cx| {
                        if let Some(ix) = w.active {
                            let id = w.buffers[ix].id;
                            w.peek_at_line(id, line, window, cx);
                        }
                        w.peek.is_some()
                    })
                    .unwrap_or(false);
                if shown {
                    break;
                }
                wait(300).await;
            }
            wait(800).await;
            shoot("change-peek").await;

            let _ = this.update_in(cx, |w, _, cx| {
                for b in w.buffers.iter_mut() {
                    b.dirty = false;
                }
                cx.notify();
            });
            let _ = std::fs::remove_dir_all(&dir);
            let _ = cx.update(|window, cx| window.dispatch_action(Box::new(super::Quit), cx));
        })
        .detach();
    }
}
