use super::*;

// Keep the entire review visible, including long digests and paths. A
// continuation cannot authorize an action. Only the last page can.
fn pages(body: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    let mut rows = 0;
    for line in body.lines() {
        let mut chars = line.chars().peekable();
        loop {
            let part: String = chars.by_ref().take(76).collect();
            if rows == 17 {
                pages.push(std::mem::take(&mut page));
                rows = 0;
            }
            if rows > 0 {
                page.push('\n');
            }
            page.push_str(&part);
            rows += 1;
            if chars.peek().is_none() {
                break;
            }
        }
    }
    if !page.is_empty() {
        pages.push(page)
    }
    pages
}

impl Interface for AppHandle {
    fn check(&self, root: &Path, req: &Value) -> Result<()> {
        if crate::main_window(self).is_none()
            || std::env::var_os("ZERUS_PROVIDER_V1_SOCKET").is_some()
        {
            return Err(UNAVAILABLE);
        }
        active(&exchange(root, &json!({"op":"list"}))?, req)
    }

    fn pick(&self, label: &str, folder: bool) -> Result<Option<PathBuf>> {
        let _dialog = DIALOG.try_acquire().map_err(|_| "busy")?;
        let window = crate::main_window(self).ok_or(UNAVAILABLE)?;
        let prompt = if folder {
            text!("Choose a folder")
        } else {
            text!("Choose a file")
        };
        let dialog = self
            .dialog()
            .file()
            .set_parent(&window)
            .set_title(format!("{} / {label}", render(&prompt)));
        let picked = if folder {
            dialog.blocking_pick_folder()
        } else {
            dialog.blocking_pick_file()
        };
        picked
            .map(|f| f.into_path().map_err(|_| "invalid"))
            .transpose()
    }

    fn approve(&self, title: &str, body: &str, accept: &str) -> Result<bool> {
        let _dialog = DIALOG.try_acquire().map_err(|_| "busy")?;
        let pages = pages(body);
        if pages.is_empty() {
            return Err("invalid");
        }
        for (i, page) in pages.iter().enumerate() {
            let window = crate::main_window(self).ok_or(UNAVAILABLE)?;
            let title = if pages.len() == 1 {
                title.to_owned()
            } else {
                format!("{title} ({}/{})", i + 1, pages.len())
            };
            let button = if i + 1 == pages.len() {
                accept.to_owned()
            } else {
                render(&text!("Next"))
            };
            let accepted = self
                .dialog()
                .message(page.clone())
                .title(title)
                .parent(&window)
                .kind(MessageDialogKind::Warning)
                .buttons(MessageDialogButtons::OkCancelCustom(
                    button,
                    render(&text!("Cancel")),
                ))
                .blocking_show();
            if !accepted || crate::main_window(self).is_none() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

#[cfg(test)]
#[test]
fn full_review_even_when_a_single_line_is_long() {
    let source = format!("{}\n\n{}", "а".repeat(2050), "0".repeat(64));
    let pages = pages(&source);
    assert!(pages.len() > 1);
    assert_eq!(pages.join("").replace('\n', ""), source.replace('\n', ""));
    assert!(pages
        .iter()
        .all(|p| p.lines().count() <= 17 && p.lines().all(|l| l.chars().count() <= 76)));
}
