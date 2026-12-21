pub enum ServerTimeRoute {
    Game,
    Auth,
}

impl ServerTimeRoute {
    pub fn body(self, server_time: i64) -> Vec<u8> {
        let kind = match self {
            Self::Game => "",
            Self::Auth => r#""type":"A","#,
        };
        format!(
            r#"{{"status":0,{kind}"msg":"OK","data":{{"serverTime":{server_time},"isHoliday":false}}}}"#
        )
        .into_bytes()
    }
}
