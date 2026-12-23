mod bundles;
mod custom_content;
mod hex {
    pub(crate) fn encode(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            s.push_str(&format!("{b:02x}"));
        }
        s
    }

    pub(crate) fn prefix(bytes: &[u8], n: usize) -> String {
        encode(&bytes[..bytes.len().min(n)])
    }
}
mod official;
mod package;
mod story;
mod tables {
    use std::collections::{BTreeMap, HashMap};

    #[derive(serde::Deserialize)]
    pub(crate) struct TableSchema {
        pub root: String,
        pub tables: HashMap<String, Vec<dtnext_data::schema::FieldSpec>>,
        #[serde(default)]
        pub enums: HashMap<String, BTreeMap<String, i64>>,
    }

    pub(crate) const TABLE_NAMES: &[&str] = &[
        "activity_table",
        "arkvent_table",
        "audio_data",
        "battle_equip_table",
        "building_data",
        "building_local_data",
        "campaign_table",
        "chapter_table",
        "char_master_table",
        "char_meta_table",
        "char_patch_table",
        "character_table",
        "charm_table",
        "charword_table",
        "checkin_table",
        "climb_tower_table",
        "clue_data",
        "cooperate_battle_table",
        "crisis_table",
        "crisis_v2_table",
        "display_meta_table",
        "enemy_database",
        "enemy_handbook_table",
        "ep_breakbuff_table",
        "extra_battlelog_table",
        "favor_table",
        "gacha_table",
        "gamedata_const",
        "handbook_info_table",
        "handbook_table",
        "handbook_team_table",
        "hotupdate_meta_table",
        "init_text",
        "item_table",
        "legion_mode_buff_table",
        "level_script_table",
        "main_text",
        "medal_table",
        "meta_ui_table",
        "mission_table",
        "open_server_table",
        "player_avatar_table",
        "range_table",
        "replicate_table",
        "retro_table",
        "roguelike_table",
        "roguelike_topic_table",
        "sandbox_perm_table",
        "sandbox_table",
        "shop_client_table",
        "skill_table",
        "skin_table",
        "special_operator_table",
        "stage_table",
        "story_review_meta_table",
        "story_review_table",
        "story_table",
        "tech_buff_table",
        "tip_table",
        "token_table",
        "uniequip_data",
        "uniequip_table",
        "zone_table",
    ];

    pub(crate) fn canonical_table(name: &str) -> Option<&'static str> {
        if !name.is_ascii() {
            return None;
        }
        const HEX_SUFFIX_LEN: usize = 6;
        let base = if name.len() > HEX_SUFFIX_LEN {
            let (table, suffix) = name.split_at(name.len() - HEX_SUFFIX_LEN);
            if suffix.bytes().all(|b| b.is_ascii_hexdigit()) {
                table
            } else {
                name
            }
        } else {
            name
        };
        TABLE_NAMES.iter().find(|t| **t == base).copied()
    }
}
mod update;

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
#[command(
    name = "data-package",
    about = "DoctorateNext 数据包工具",
    after_help = "资源历史脚本（在仓库根目录独立运行）\n  \
                  python tools/data-package/history/resource_history.py --help\n  \
                  python tools/data-package/history/register_cdn_snapshot.py --help"
)]
struct Args {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Debug, Subcommand)]
enum Cmd {
    /// 读取本机游戏剧情。
    Story {
        #[command(subcommand)]
        command: story::Command,
    },
    /// 初始化、检查和导出自定义内容工程。
    CustomContent {
        #[command(subcommand)]
        command: custom_content::Command,
    },
    /// 下载/校验并原子发布官方 Excel、商店及卡池资源（不热切运行中的服务）
    Update {
        #[arg(long, default_value = "config/resources.toml")]
        config: PathBuf,
        /// 定时检查间隔（秒）；不指定则执行一次。失败保留当前发布并等待下一轮。
        #[arg(long, value_parser = clap::value_parser!(u64).range(60..))]
        watch: Option<u64>,
    },
    /// 官服账号：手机号密码登录、导出卡池详情与战斗录像（只读）
    Official {
        #[command(subcommand)]
        command: official::Command,
    },
    /// 只校验资源更新器配置，不下载、不读凭据、不写资源库。
    CheckConfig {
        #[arg(long, default_value = "config/resources.toml")]
        config: PathBuf,
    },
    /// Read the active installed Windows resource version without modifying the client.
    InspectInstalled {
        #[arg(long)]
        game_dir: PathBuf,
    },
    /// Rebuild rule type declarations in a verified, already decoded release. Never changes the original or current.
    ReindexRelease {
        #[arg(long)]
        root: PathBuf,
        #[arg(long)]
        release: String,
        #[arg(long)]
        game_dir: PathBuf,
    },
    /// Verify a local release and print its identity and package path as JSON.
    InspectRelease {
        #[arg(long)]
        root: PathBuf,
        /// Select a named release instead of current. If current is absent, print null.
        #[arg(long)]
        release: Option<String>,
    },
    /// 生成并校验独立候选，不改 current.json；stdout 为 JSON。
    Prepare {
        #[arg(long, default_value = "config/resources.toml")]
        config: PathBuf,
        /// 指定目标资源版本，若发现上游已变则停止。
        #[arg(long)]
        expect_res_version: Option<String>,
        #[arg(long, hide = true)]
        expect_root: Option<PathBuf>,
        /// 从已安装游戏准备时，将资源和缓存放入这座已选的本机资源库。
        #[arg(long, requires = "game_dir", conflicts_with = "expect_root")]
        library_root: Option<PathBuf>,
        #[arg(long, requires = "installed_client_version")]
        game_dir: Option<PathBuf>,
        #[arg(long, requires = "game_dir")]
        installed_client_version: Option<String>,
        /// 以确切的已核验发行 ID 制作离线候选；保留原发行的同版内容。
        #[arg(long, conflicts_with_all = ["game_dir", "library_root"])]
        from_release: Option<String>,
        /// 既有发行所在的资源库；省略时使用配置中的资源库。
        #[arg(long, requires = "from_release")]
        source_root: Option<PathBuf>,
    },
    /// 列出每个 .dat 里解出的 TextAsset（名称/大小/类型猜测）
    List {
        #[arg(long)]
        input: PathBuf,
        #[arg(long, default_value_t = 50)]
        limit_bundles: usize,
    },
    /// 扫描所有 .dat，只报告命中官方表名的 TextAsset（含 6 位 hex 后缀归一化）
    Scan {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        hot_update: Option<PathBuf>,
        #[arg(long)]
        limit_bundles: Option<usize>,
    },
    /// 选出每个官方表的最新 FBO（按 hot_update_list cid），落盘成内容包
    Build {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        hot_update: PathBuf,
        #[arg(long)]
        output: PathBuf,
    },
    /// 离线校验已登记文件；可另外指定发布身份和工作流依赖
    Verify {
        #[arg(
            long,
            required_unless_present = "resource_root",
            conflicts_with = "resource_root"
        )]
        package: Option<PathBuf>,
        #[arg(long)]
        resource_root: Option<PathBuf>,
        #[arg(long, requires = "resource_root")]
        release: Option<String>,
        /// 核对当前构建工具的完整官方表清单，不适用于有意裁剪的历史包。
        #[arg(long)]
        complete: bool,
        /// 校验调用方指定的表和字段探针（JSON v1）。
        #[arg(long)]
        contract: Option<PathBuf>,
        #[arg(long)]
        require_table: Vec<String>,
        #[arg(long)]
        optional_table: Vec<String>,
        #[arg(long)]
        expect_content_hash: Option<String>,
        #[arg(long)]
        expect_fingerprint: Option<String>,
        /// 输出确定顺序的 JSON 报告；失败仍返回非零。
        #[arg(long)]
        json: bool,
    },
    /// 生成主键索引 sidecar（schema 驱动，写入 pkg/index/ 并更新 manifest）
    Index {
        #[arg(long)]
        package: PathBuf,
        #[arg(long)]
        schemas: PathBuf,
    },
    /// 解包 .dat 并把 TextAsset 落盘 + 生成部分 manifest（JSON）
    Extract {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        output: PathBuf,
        #[arg(long)]
        limit_bundles: Option<usize>,
    },
}

fn main_inner() -> Result<()> {
    let args = Args::parse();
    match args.cmd {
        Cmd::Story { command } => story::run(command),
        Cmd::CustomContent { command } => custom_content::run(command),
        Cmd::Update { config, watch } => update::run(&config, watch),
        Cmd::Official { command } => official::run(command),
        Cmd::ReindexRelease {
            root,
            release,
            game_dir,
        } => update::reindex(&root, &release, &game_dir),
        Cmd::CheckConfig { config } => update::check_config(&config),
        Cmd::InspectInstalled { game_dir } => update::inspect_installed(&game_dir),
        Cmd::InspectRelease { root, release } => update::inspect_release(&root, release.as_deref()),
        Cmd::Prepare {
            config,
            expect_res_version,
            expect_root,
            library_root,
            game_dir,
            installed_client_version,
            from_release,
            source_root,
        } => update::prepare(
            &config,
            expect_res_version.as_deref(),
            expect_root.as_deref(),
            library_root.as_deref(),
            game_dir.as_deref().zip(installed_client_version.as_deref()),
            from_release
                .as_deref()
                .map(|id| (id, source_root.as_deref())),
        ),
        Cmd::List {
            input,
            limit_bundles,
        } => bundles::list(&input, limit_bundles),
        Cmd::Scan {
            input,
            hot_update,
            limit_bundles,
        } => bundles::scan(&input, hot_update.as_deref(), limit_bundles),
        Cmd::Build {
            input,
            hot_update,
            output,
        } => package::build(&input, &hot_update, &output),
        Cmd::Verify {
            package,
            resource_root,
            release,
            complete,
            contract,
            require_table,
            optional_table,
            expect_content_hash,
            expect_fingerprint,
            json,
        } => package::verify_with(package::VerifyOptions {
            package: package.as_deref(),
            resource_root: resource_root.as_deref(),
            release: release.as_deref(),
            complete,
            contract: contract.as_deref(),
            require_table: &require_table,
            optional_table: &optional_table,
            expect_content_hash: expect_content_hash.as_deref(),
            expect_fingerprint: expect_fingerprint.as_deref(),
            json,
        })
        .map(|_| ()),
        Cmd::Index { package, schemas } => package::index_package(&package, &schemas).map(|_| ()),
        Cmd::Extract {
            input,
            output,
            limit_bundles,
        } => bundles::extract(&input, &output, limit_bundles),
    }
}

fn main() -> std::process::ExitCode {
    dtnext_log::cli("data-package", main_inner)
}
