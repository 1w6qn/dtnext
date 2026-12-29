use dtnext_rules_core::prelude::*;

pub(crate) fn main_or_resource(package: &Package, id: &str) -> bool {
    package.stage(id).is_some_and(|stage| {
        matches!(
            stage.enum_name("StageType", dtnext_data::enums::STAGE_TYPE),
            Some("MAIN" | "SUB" | "DAILY")
        )
    })
}

pub(crate) fn roster<'a>(id: &str, detail: Record<'a>, now: i64) -> RuleResult<Vec<&'a str>> {
    let Some(rows) = detail.list("FavorUpList").filter(|rows| !rows.is_empty()) else {
        return Ok(historical(id, now).to_vec());
    };
    let mut result = Vec::new();
    for index in 0..rows.len() {
        let row = rows.table(index).and_then(|row| row.table("Value"))
            .or_internal("活动信赖加成条目无效")?;
        let start = row.require_i64("DisplayStartTime")?;
        let end = row.require_i64("DisplayEndTime")?;
        if now >= start && (end <= 0 || now <= end) {
            result.push(row.require_str("CharId")?);
        }
    }
    Ok(result)
}

// 已结束活动的内容包常留空表，名单取各期公告及 PRTS。生于黑夜追加的三人按遗愿焰火开服时间计入。
fn historical(id: &str, now: i64) -> &'static [&'static str] {
    match id {
        "act3d0" => &["char_340_shwaz", "char_348_ceylon", "char_326_glacus", "char_298_susuro"],
        "act9d0" if now < 1_588_320_000 => &["char_250_phatom", "char_254_vodfox", "char_333_sidero", "char_301_cutter"],
        "act9d0" | "act17d5" => &["char_113_cqbw", "char_400_weedy", "char_250_phatom", "char_401_elysm", "char_254_vodfox", "char_333_sidero", "char_301_cutter"],
        "act13d5" | "act7sre" => &["char_265_sophia", "char_423_blemsh", "char_346_aosta", "char_381_bubble"],
        "act13d2" => &["char_263_skadi", "char_220_grani", "char_164_nightm", "char_137_brownb"],
        "act11d0" | "act5sre" => &["char_358_lisa", "char_345_folnic", "char_294_ayer", "char_328_cammou"],
        "act12d0" | "act6sre" => &["char_416_zumama", "char_411_tomimi", "char_415_flint", "char_366_acdrop"],
        "act15d0" | "act8sre" => &["char_264_f12yin", "char_214_kafka", "char_451_robin", "char_440_pinecn"],
        "act16d5" | "act9sre" => &["char_2015_dusk", "char_362_saga", "char_455_nothin", "char_1011_lava2"],
        "act17d0" | "act1r6sre" => &["char_456_ash", "char_457_blitz", "char_458_rfrost", "char_459_tachak"],
        "act18d0" | "act10sre" => &["char_472_pasngr", "char_363_toddi", "char_304_zebra"],
        "act18d3" | "act11sre" => &["char_1012_skadi2", "char_003_kalts", "char_474_glady", "char_475_akafyu"],
        "act14side" | "act14sre" => &["char_206_gnosis", "char_4013_kjera", "char_422_aurora"],
        "act15side" | "act15sre" => &["char_2023_ling", "char_322_lmlee", "char_1021_kroos2", "char_476_blkngt"],
        "act16side" | "act16sre" => &["char_300_phenxi", "char_4036_forcer", "char_4016_kazema"],
        "act18side" | "act18sre" => &["char_4046_ebnhlz", "char_1024_hbisc2", "char_4047_pianst"],
        "act22side" | "act22sre" => &["char_1020_reed2", "char_297_hamoni", "char_4017_puzzle"],
        "act23side" | "act23sre" => &["char_2024_chyue", "char_4080_lin", "char_493_firwhl", "char_4078_bdhkgt"],
        "act26side" | "act26sre" => &["char_1032_excu2", "char_4015_spuria", "char_498_inside"],
        "act28side" | "act28sre" => &["char_1034_jesca2", "char_4105_almond", "char_4104_coldst"],
        "act30side" | "act30sre" => &["char_4116_blkkgt", "char_4114_harold", "char_194_leto"],
        "act31side" | "act31sre" => &["char_2025_shu", "char_4121_zuole", "char_4122_grabds", "char_4119_wanqin"],
        "act33side" | "act33sre" => &["char_4132_ascln", "char_446_aroma", "char_4131_odda", "char_4130_luton"],
        "act34side" | "act34sre" => &["char_4145_ulpia", "char_4079_haini", "char_4137_udflow"],
        "act37side" | "act37sre" => &["char_1019_siege2", "char_4162_cathy", "char_487_bobb"],
        "act39side" | "act39sre" => &["char_1039_thorn2", "char_4164_tecno", "char_4163_rosesa"],
        "act40side" | "act40sre" => &["char_2026_yu", "char_1040_blaze2", "char_4052_surfer", "char_4172_xingzh"],
        "act41side" | "act41sre" => &["char_450_necras", "char_4171_wulfen", "char_4177_brigid"],
        "act43side" | "act43sre" => &["char_1042_phatm2", "char_4191_tippi", "char_4198_christ"],
        "act47side" | "act47sre" => &["char_4212_nasti", "char_4214_cairn", "char_4213_skybx"],
        "act48side" => &["char_4056_titi", "char_1022_flwr2", "char_4166_varkis"],
        "act49side" => &["char_2027_wang", "char_1050_chen3", "char_4222_taraxa", "char_4221_ju"],
        "act51side" => &["char_1051_headb2", "char_4224_turdus", "char_4223_botany"],
        "act52side" => &["char_4231_clemnt", "char_393_toledo", "char_4232_hbound"],
        "act56side" => &["char_4152_morphs", "char_4240_roland", "char_4241_renatu"],
        "act19side" | "act19sre" => &crate::act19side::FAVOR,
        "act32side" => &crate::act32side::FAVOR,
        "act4d0" => &["char_248_mgllan", "char_279_excu", "char_131_flameb", "char_190_clour"],
        "act7d5" => &["char_2013_cerber", "char_306_leizi"],
        "act10d5" => &["char_197_poca", "char_373_lionhd", "char_258_podego", "char_405_absin"],
        "act13d0" => &["char_350_surtr", "char_365_aprl", "char_388_mint", "char_271_spikes"],
        "act15d5" => &["char_332_archet", "char_338_iris", "char_452_bstalk"],
        "act7mini" => &["char_426_billro", "char_478_kirara", "char_369_bena", "char_469_indigo"],
        "act9mini" => &["char_430_fartth", "char_431_ashlok"],
        "act10mini" => &["char_377_gdglow", "char_492_quercu"],
        "act12mini" => &["char_4064_mlynar", "char_4032_provs"],
        "act13mini" => &["char_4067_lolxh"],
        "act14mini" => &["char_4082_qiubai", "char_4083_chimes"],
        "act15mini" => &["char_2012_typhon", "char_341_sntlla"],
        "act16mini" => &["char_4117_ray", "char_4081_warmy"],
        "act17mini" => &["char_4146_nymph", "char_4147_mitm"],
        "act18mini" => &["char_4010_etlchi", "char_4173_nowell"],
        "act19mini" => &["char_1043_leizi2", "char_4196_reckpr"],
        "act20mini" => &["char_4037_demetr", "char_4031_liesel"],
        "act21mini" => &["char_4229_aphris", "char_4234_pedro"],
        _ => &[],
    }
}
