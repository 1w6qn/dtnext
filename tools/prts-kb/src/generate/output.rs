use super::{corpus::Sources, Options, Output};
use anyhow::{ensure, Context, Result};
use serde_json::ser::PrettyFormatter;
use std::{
    fs,
    io::{ErrorKind, Write},
    path::Path,
};
use tempfile::NamedTempFile;

pub(super) fn export_sources(path: &Path, sources: &Sources) -> Result<()> {
    ensure!(
        path.parent().is_some_and(|p| !p.as_os_str().is_empty()),
        "请提供带目录的公开输入导出路径"
    );
    ensure!(!path.exists(), "公开输入导出文件已存在，不覆盖");
    crate::save_json(path, sources, false)
}

pub(super) fn publish(options: &Options, outputs: &[Output]) -> Result<()> {
    let root = match &options.output {
        Some(path) => path,
        None if options.write => &options.data,
        None => {
            println!("预览完成；未改动业务文件。");
            return Ok(());
        }
    };

    // 任一源文件变动或序列化失败时，所有业务文件都应保持原样。
    let mut files = Vec::new();
    for output in outputs {
        if !output.changed && options.output.is_none() {
            continue;
        }
        output.verify_source(&options.data.join(output.name))?;
        let dest = root.join(output.name);
        files.push((output.stage(&dest)?, dest));
    }
    for (file, dest) in files {
        file.persist(&dest)
            .with_context(|| format!("替换 {}", dest.display()))?;
        println!("已写 {}", dest.display());
    }
    Ok(())
}

impl Output {
    fn verify_source(&self, path: &Path) -> Result<()> {
        match fs::read(path) {
            Ok(bytes) => ensure!(
                self.original.as_deref() == Some(bytes.as_slice()),
                "源已更改，停止：{}",
                path.display()
            ),
            Err(error) => ensure!(
                error.kind() == ErrorKind::NotFound && self.original.is_none(),
                "源读取失败：{}",
                path.display()
            ),
        }
        Ok(())
    }

    fn stage(&self, dest: &Path) -> Result<NamedTempFile> {
        let dir = dest.parent().context("输出目录无效")?;
        fs::create_dir_all(dir)?;
        let mut file = NamedTempFile::new_in(dir)?;
        if let Some(bytes) = self.original.as_deref().filter(|_| !self.changed) {
            file.write_all(bytes)?;
        } else {
            self.write_json(&mut file)?;
            writeln!(file)?;
        }
        file.flush()?;
        Ok(file)
    }

    fn write_json(&self, writer: impl Write) -> serde_json::Result<()> {
        if !self.pretty {
            return serde_json::to_writer(writer, &self.value);
        }
        let indent = vec![b' '; self.indent_width()];
        let formatter = PrettyFormatter::with_indent(&indent);
        let mut serializer = serde_json::Serializer::with_formatter(writer, formatter);
        serde::Serialize::serialize(&self.value, &mut serializer)
    }

    fn indent_width(&self) -> usize {
        self.original
            .as_deref()
            .unwrap_or_default()
            .split(|b| *b == b'\n')
            .nth(1)
            .map(|line| line.iter().take_while(|b| **b == b' ').count())
            .filter(|n| (1..=16).contains(n))
            .unwrap_or(2)
    }
}
