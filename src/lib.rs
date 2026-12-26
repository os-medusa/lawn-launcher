// SPDX-License-Identifier: BSD-3-Clause
#[cfg(feature = "gui")]
mod catalog;
pub mod cell_motion;
pub mod config;
pub mod drag;
pub mod folder;
pub mod indicator;
pub mod metrics;
pub mod model;
pub mod motion;
pub mod navigation;
pub mod provider;
#[cfg(feature = "gui")]
mod service;
#[cfg(feature = "gui")]
mod ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    Classic,
    FullScreen,
}
impl Variant {
    pub fn app_id(self) -> &'static str {
        match self {
            Self::Classic => config::CLASSIC_ID,
            Self::FullScreen => config::FULLSCREEN_ID,
        }
    }
    pub fn title(self) -> &'static str {
        match self {
            Self::Classic => "Lawn Launcher Classic",
            Self::FullScreen => "Lawn Launcher FullScreen",
        }
    }
    pub fn has_categories(self) -> bool {
        self == Self::Classic
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Provider,
    Show,
    Preview,
    PreviewFixture,
    List,
    Fixture,
    Help,
    Version,
}
pub fn parse_args(args: &[String]) -> Result<Mode, &'static str> {
    match args {
        [] => Ok(Mode::Show),
        [a] => match a.as_str() {
            "--provider" => Ok(Mode::Provider),
            "--show" => Ok(Mode::Show),
            "--preview" => Ok(Mode::Preview),
            "--preview-fixture" => Ok(Mode::PreviewFixture),
            "--list" => Ok(Mode::List),
            "--check-fixture" => Ok(Mode::Fixture),
            "--help" | "-h" => Ok(Mode::Help),
            "--version" => Ok(Mode::Version),
            _ => Err("unknown launcher option; see --help"),
        },
        _ => Err("select exactly one launcher mode"),
    }
}
pub fn fixture_model() -> model::Model {
    use model::{App, Folder, Layout, Model};
    let app = |id: &str, name: &str, category: &str, icon: &str| App {
        id: id.into(),
        name: name.into(),
        generic_name: String::new(),
        comment: String::new(),
        icon: icon.into(),
        categories: vec![category.into()],
    };
    let mut model = Model::new(Layout {
        initialized: true,
        order: vec!["beta".into(), "folder:1".into(), "alpha".into()],
        folders: vec![Folder {
            id: "folder:1".into(),
            name: "Tools".into(),
            children: vec!["terminal".into(), "calc".into()],
        }],
        favorites: vec!["alpha".into()],
        known: vec![
            "alpha".into(),
            "beta".into(),
            "terminal".into(),
            "calc".into(),
        ],
        new_installed: vec![],
    });
    model.reconcile(vec![
        app("alpha", "Alpha Paint", "Graphics", "applications-graphics"),
        app("beta", "Браузер", "Network", "web-browser"),
        app("terminal", "Терминал", "Utility", "utilities-terminal"),
        app("calc", "Calculator", "Utility", "accessories-calculator"),
    ]);
    model
}
pub fn run(variant: Variant) -> Result<(), Box<dyn std::error::Error>> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    match parse_args(&args)? {
        Mode::Version => println!("{} {}", variant.app_id(), env!("CARGO_PKG_VERSION")),
        Mode::Help => println!(
            "{}\n  --show             Show ordinary provider window (default)\n  --provider         Start hidden D-Bus provider\n  --preview          Independent ordinary preview; no D-Bus or persistent writes\n  --preview-fixture  Same preview with deterministic synthetic catalog; no real launch\n  --list             List currently discovered applications\n  --check-fixture    Print synthetic shared model and layout checks\n  --version",
            variant.title()
        ),
        Mode::Fixture => {
            let mut m = fixture_model();
            println!("{}", variant.app_id());
            for row in m.ordered_rows() {
                println!("{}\t{}\t{}", row.id, row.name, row.children.len());
            }
            m.set_query("терминал");
            for row in m.visible_rows() {
                println!("search\t{}\t{}", row.id, row.name);
            }
        }
        mode => {
            #[cfg(feature = "gui")]
            {
                ui::run(variant, mode)?;
            }
            #[cfg(not(feature = "gui"))]
            {
                let _ = mode;
                return Err("GUI/catalog support not built (enable default gui feature)".into());
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_and_cli_are_independent() {
        assert_ne!(Variant::Classic.app_id(), Variant::FullScreen.app_id());
        assert!(Variant::Classic.has_categories());
        assert!(!Variant::FullScreen.has_categories());
        assert_eq!(parse_args(&[]), Ok(Mode::Show));
        assert_eq!(parse_args(&["--preview".into()]), Ok(Mode::Preview));
        assert!(parse_args(&["--preview".into(), "--provider".into()]).is_err());
    }
    #[test]
    fn fixture_keeps_unsorted_order_in_both_and_search_children() {
        let mut m = fixture_model();
        assert_eq!(
            m.ordered_rows()
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["beta", "folder:1", "alpha"]
        );
        m.select_category(model::FAVORITES);
        assert_eq!(
            m.visible_rows()
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["alpha"]
        );
        m.set_query("ТЕРМИНАЛ");
        assert_eq!(
            m.visible_rows()
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["terminal"]
        );
        m.set_query("");
        assert_eq!(
            m.visible_rows()
                .iter()
                .map(|r| r.id.as_str())
                .collect::<Vec<_>>(),
            ["alpha"]
        );
    }
}
