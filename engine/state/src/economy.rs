use anyhow::{anyhow, Result};
use serde_json::Value;

use crate::{slots::Val, PlayerState, Replacement};

macro_rules! wallet_currencies {
    ($($currency:ident => $field:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        pub enum WalletCurrency {
            $($currency),+
        }

        impl WalletCurrency {
            pub const ALL: [Self; 16] = [$(Self::$currency),+];

            pub const fn status_field(self) -> &'static str {
                match self {
                    $(Self::$currency => $field),+
                }
            }

            pub fn from_status_field(field: &str) -> Option<Self> {
                match field {
                    $($field => Some(Self::$currency),)+
                    _ => None,
                }
            }
        }
    };
}

wallet_currencies! {
    Gold => "gold",
    AndroidDiamond => "androidDiamond",
    IosDiamond => "iosDiamond",
    DiamondShard => "diamondShard",
    HggShard => "hggShard",
    LggShard => "lggShard",
    ClassicShard => "classicShard",
    SocialPoint => "socialPoint",
    PracticeTicket => "practiceTicket",
    RecruitLicense => "recruitLicense",
    InstantFinishTicket => "instantFinishTicket",
    GachaTicket => "gachaTicket",
    TenGachaTicket => "tenGachaTicket",
    ClassicGachaTicket => "classicGachaTicket",
    ClassicTenGachaTicket => "classicTenGachaTicket",
    Ap => "ap",
}

pub(crate) fn ensure_unowned_write(path: &[&str]) -> Result<()> {
    match path {
        ["inventory", ..] | ["status"] => Err(anyhow!(
            "owned economy state requires typed commands or explicit snapshot restoration"
        )),
        ["status", field, ..] if WalletCurrency::from_status_field(field).is_some() => {
            Err(anyhow!("wallet balance requires a typed currency command"))
        }
        _ => Ok(()),
    }
}

impl PlayerState {
    pub fn wallet_balance(&mut self, currency: WalletCurrency) -> i64 {
        self.get_i64(&["status", currency.status_field()])
            .unwrap_or(0)
    }

    /// 余额上限、溢出和扣款条件由规则层判定。
    #[track_caller]
    pub fn wallet_set(&mut self, currency: WalletCurrency, balance: i64) -> Result<bool> {
        self.set_leaf(&["status", currency.status_field()], Val::Int(balance))
    }

    pub fn inventory_count(&mut self, item_id: &str) -> i64 {
        self.get_i64(&["inventory", item_id]).unwrap_or(0)
    }

    #[track_caller]
    pub fn inventory_set(&mut self, item_id: &str, count: i64) -> Result<bool> {
        self.set_leaf(&["inventory", item_id], Val::Int(count))
    }

    /// 初始化清理不会向客户端下发删除标记。
    #[track_caller]
    pub fn inventory_remove(&mut self, item_id: &str) -> Result<bool> {
        self.remove_value_inner(&["inventory", item_id], false)
    }

    #[track_caller]
    pub fn inventory_remove_with_delta(&mut self, item_id: &str) -> Result<bool> {
        self.remove_value_inner(&["inventory", item_id], true)
    }

    /// 结果日志预检和实际恢复共用分区约束，预检不需要构造临时玩家。
    pub fn validate_restored_partition(key: &str, value: &Value) -> Result<()> {
        Self::validate_partition_with(key, || std::borrow::Cow::Borrowed(value))
    }

    pub(crate) fn validate_partition_with<'a>(
        key: &str,
        read: impl FnOnce() -> std::borrow::Cow<'a, Value>,
    ) -> Result<()> {
        if key.is_empty() || key.chars().any(char::is_control) {
            return Err(anyhow!("invalid restored partition key"));
        }
        match key {
            "inventory" => {
                let value = read();
                let items = value
                    .as_object()
                    .ok_or_else(|| anyhow!("restored inventory must be an object"))?;
                if items.values().any(|count| count.as_i64().is_none()) {
                    return Err(anyhow!("restored inventory counts must be signed integers"));
                }
            }
            "status" => {
                let value = read();
                let profile = value
                    .as_object()
                    .ok_or_else(|| anyhow!("restored status must be an object"))?;
                for currency in WalletCurrency::ALL {
                    if profile
                        .get(currency.status_field())
                        .is_some_and(|balance| balance.as_i64().is_none())
                    {
                        return Err(anyhow!("restored wallet balance must be a signed integer"));
                    }
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// 仅供恢复、种子和导入使用。业务写入仍走钱包与库存接口。
    pub fn restore_partition(&mut self, key: &str, value: Value) -> Result<bool> {
        Self::validate_restored_partition(key, &value)?;
        self.replace_partition(key, serde_json::to_vec(&value)?, Replacement::Restore)
    }
}
