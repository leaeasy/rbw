pub use crate::status::Status;
use std::sync::mpsc;

#[derive(Clone)]
pub enum Command {
    Show,
    QuickQuery,
    Toggle,
    Sync,
    SyncFinished(Result<(), String>),
    Lock,
    Quit,
}

pub struct Tray {
    tx: mpsc::Sender<Command>,
    dark: bool,
    status: Status,
    icons: [Vec<ksni::Icon>; 2],
    unlocked: bool,
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "rbw-gui".into()
    }
    fn title(&self) -> String {
        format!("{} — {}", super::APP_NAME, self.status.label())
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: format!("{} — {}", super::APP_NAME, self.status.label()),
            description: if self.status == Status::Offline && self.unlocked {
                "离线，本地密码库可用".into()
            } else if self.unlocked {
                "密码库已解锁".into()
            } else {
                "密码库未解锁".into()
            },
            ..Default::default()
        }
    }
    fn activate(&mut self, _: i32, _: i32) {
        let _ = self.tx.send(Command::Toggle);
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        let icon = &self.icons[usize::from(self.dark)][self.status as usize];
        vec![ksni::Icon {
            width: icon.width,
            height: icon.height,
            data: icon.data.clone(),
        }]
    }
    fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
        use ksni::menu::StandardItem;
        vec![
            StandardItem {
                label: "显示窗口".into(),
                icon_name: "window-new".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(Command::Show);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "密码查询".into(),
                icon_name: "edit-find".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(Command::QuickQuery);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "同步密码库".into(),
                icon_name: "view-refresh".into(),
                enabled: !matches!(
                    self.status,
                    Status::Syncing | Status::Loading
                ),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(Command::Sync);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "锁定密码库".into(),
                icon_name: "system-lock-screen".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(Command::Lock);
                }),
                ..Default::default()
            }
            .into(),
            ksni::MenuItem::Separator,
            StandardItem {
                label: "退出应用".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|this: &mut Self| {
                    let _ = this.tx.send(Command::Quit);
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

pub fn start(
    tx: mpsc::Sender<Command>,
    dark: bool,
    status: Status,
) -> anyhow::Result<ksni::blocking::Handle<Tray>> {
    use ksni::blocking::TrayMethods as _;
    let icons = [load_icons(false)?, load_icons(true)?];
    Ok(Tray {
        tx,
        dark,
        status,
        unlocked: false,
        icons,
    }
    .spawn()?)
}

pub fn set_theme(handle: &ksni::blocking::Handle<Tray>, dark: bool) {
    handle.update(|tray| tray.dark = dark);
}

pub fn set_status(
    handle: &ksni::blocking::Handle<Tray>,
    status: Status,
    unlocked: bool,
) {
    handle.update(|tray| {
        tray.status = status;
        tray.unlocked = unlocked;
    });
}

fn load_icons(dark: bool) -> anyhow::Result<Vec<ksni::Icon>> {
    Status::ALL
        .into_iter()
        .map(|status| render_icon(status.svg(), dark))
        .collect()
}

fn render_icon(svg: &str, dark: bool) -> anyhow::Result<ksni::Icon> {
    // Adapt the symbolic icon's foreground to the active theme.
    let svg =
        svg.replace("#232629", if dark { "#fcfcfc" } else { "#232629" });
    let tree =
        resvg::usvg::Tree::from_data(svg.as_bytes(), &Default::default())?;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(32, 32)
        .ok_or_else(|| anyhow::anyhow!("无法创建托盘图标"))?;
    let scale = (32. / tree.size().width()).min(32. / tree.size().height());
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::from_scale(scale, scale).post_translate(
            (32. - tree.size().width() * scale) / 2.,
            (32. - tree.size().height() * scale) / 2.,
        ),
        &mut pixmap.as_mut(),
    );
    let mut data = Vec::with_capacity(32 * 32 * 4);
    for pixel in pixmap.pixels() {
        // SNI requires straight-alpha, network-order ARGB.
        let pixel = pixel.demultiply();
        data.extend_from_slice(&[
            pixel.alpha(),
            pixel.red(),
            pixel.green(),
            pixel.blue(),
        ]);
    }
    Ok(ksni::Icon {
        width: 32,
        height: 32,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_status_icons_have_distinct_visible_pixels() {
        for dark in [false, true] {
            let icons = load_icons(dark).unwrap();
            for (i, icon) in icons.iter().enumerate() {
                assert_eq!(
                    (icon.width, icon.height, icon.data.len()),
                    (32, 32, 4096)
                );
                assert!(icon.data.chunks_exact(4).any(|p| p[0] != 0));
                for other in &icons[..i] {
                    assert_ne!(icon.data, other.data);
                }
            }
        }
        assert_ne!(
            load_icons(false).unwrap()[0].data,
            load_icons(true).unwrap()[0].data
        );
    }
}
