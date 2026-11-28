pub(super) enum Answer {
    Daily {
        group: &'static str,
        orche: &'static str,
    },
    Major {
        product: &'static str,
    },
    Rare {
        product: &'static str,
    },
}

// 首开和复刻的 InvestDataMap 将 66 个例行编号指向 21 份剧情脚本。
// 拟合答案来自 PRTS 金律记录，与 Activities/act29side/chat_1..28 的提示核对。
pub(super) fn answer(npc: &str) -> Option<Answer> {
    let (group, orche) = match npc {
        "act29side_majorInvest_1" => {
            return Some(Answer::Major {
                product: "product_71",
            });
        }
        "act29side_majorInvest_2" => {
            return Some(Answer::Major {
                product: "product_49",
            });
        }
        "act29side_majorInvest_3" => {
            return Some(Answer::Major {
                product: "product_21",
            });
        }
        "act29side_majorInvest_4" => {
            return Some(Answer::Major {
                product: "product_11",
            });
        }
        "act29side_majorInvest_5" => {
            return Some(Answer::Major {
                product: "product_67",
            });
        }
        "act29side_majorInvest_6" => {
            return Some(Answer::Major {
                product: "product_59",
            });
        }
        "act29side_hiddenInvest_1" => {
            return Some(Answer::Rare {
                product: "product_81",
            });
        }
        "invest_1" | "invest_2" | "invest_3" | "invest_17" | "invest_22" | "invest_23"
        | "invest_38" | "invest_43" | "invest_44" | "invest_59" | "invest_64" => {
            ("productType_1", "orche_1")
        }
        "invest_10" | "invest_31" | "invest_52" => ("productType_1", "orche_2"),
        "invest_6" | "invest_27" | "invest_48" => ("productType_1", "orche_3"),
        "invest_4" | "invest_5" | "invest_15" | "invest_18" | "invest_21" | "invest_25"
        | "invest_26" | "invest_36" | "invest_39" | "invest_46" | "invest_47" | "invest_57"
        | "invest_60" | "invest_65" => ("productType_2", "orche_1"),
        "invest_19" | "invest_40" | "invest_61" => ("productType_2", "orche_2"),
        "invest_16" | "invest_37" | "invest_58" => ("productType_2", "orche_3"),
        "invest_12" | "invest_14" | "invest_20" | "invest_33" | "invest_41" | "invest_54"
        | "invest_62" => ("productType_3", "orche_1"),
        "invest_8" | "invest_11" | "invest_29" | "invest_50" => ("productType_3", "orche_2"),
        "invest_7" | "invest_13" | "invest_28" | "invest_34" | "invest_49" | "invest_55"
        | "invest_66" => ("productType_3", "orche_3"),
        "invest_24" | "invest_35" | "invest_45" | "invest_56" => ("productType_4", "orche_1"),
        "invest_32" | "invest_53" => ("productType_4", "orche_2"),
        "invest_9" | "invest_30" | "invest_42" | "invest_51" | "invest_63" => {
            ("productType_4", "orche_3")
        }
        _ => return None,
    };
    Some(Answer::Daily { group, orche })
}
