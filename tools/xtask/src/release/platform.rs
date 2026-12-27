use crate::{gui, tool_catalog};
use anyhow::{Result, ensure};
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Platform {
    Core,
    Service,
    Gpui,
    Linux,
}

impl clap::ValueEnum for Platform {
    fn value_variants<'a>() -> &'a [Self] {
        &[Self::Core, Self::Service, Self::Gpui, Self::Linux]
    }

    fn to_possible_value(&self) -> Option<clap::builder::PossibleValue> {
        Some(clap::builder::PossibleValue::new(self.id()))
    }
}

pub(super) struct Component {
    pub(super) id: &'static str,
    pub(super) package: &'static str,
    pub(super) path: &'static str,
    pub(super) check_help: bool,
}

impl Platform {
    pub(super) const fn id(self) -> &'static str {
        match self {
            Self::Core => "windows-x64-core",
            Self::Service => "windows-x64-service",
            Self::Gpui => "windows-x64-gpui",
            Self::Linux => "linux-x64",
        }
    }

    pub(super) fn target(self) -> &'static str {
        match self {
            Self::Core | Self::Service => "x86_64-pc-windows-gnu",
            Self::Gpui => gui::TARGET,
            Self::Linux => "x86_64-unknown-linux-gnu",
        }
    }

    pub(super) fn manifest(self) -> &'static str {
        if self == Self::Gpui {
            gui::MANIFEST
        } else {
            "Cargo.toml"
        }
    }

    pub(super) fn profile(self) -> &'static str {
        if self == Self::Gpui {
            "release"
        } else {
            "production"
        }
    }

    pub(super) fn cache(self) -> &'static str {
        if self == Self::Service {
            Self::Core.id()
        } else {
            self.id()
        }
    }

    pub(super) fn components(self) -> Result<Vec<Component>> {
        let mut components = Vec::new();
        for tool in tool_catalog::tools() {
            if (self == Self::Service && !tool.service)
                || (self == Self::Gpui) != (tool.id == "gui")
            {
                continue;
            }
            let path = if self == Self::Linux {
                let Some(path) = tool.unix else { continue };
                path
            } else {
                tool.windows_path()
            };
            ensure!(
                Path::new(path)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
                    && !path.contains('\\'),
                "无效的归档路径 {path}"
            );
            components.push(Component {
                id: tool.id,
                package: tool.package,
                path,
                check_help: tool.check_help,
            });
        }
        if self == Self::Gpui {
            components.push(Component {
                id: "launcher",
                package: tool_catalog::required("gui").package,
                path: tool_catalog::LAUNCHER,
                check_help: false,
            });
        }
        ensure!(!components.is_empty(), "没有匹配 {} 的发布组件", self.id());
        Ok(components)
    }
}
