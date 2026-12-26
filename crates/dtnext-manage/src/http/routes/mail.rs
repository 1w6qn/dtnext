use super::{unknown_route, AdminRequest};
use crate::backend::Backend;
use crate::http::protocol::{parse_input, query_param, ApiError};
use dtnext_ops::mail::{MailDraft, MailOperation};

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorMailBody {
    id: Option<i64>,
    draft: MailDraft,
    key: Option<String>,
    digest: Option<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct OperatorMailTarget {
    id: i64,
}

impl<B: Backend> AdminRequest<'_, B> {
    pub(super) fn mail_operation(
        &self,
        action: &str,
        body: &[u8],
    ) -> Result<MailOperation, ApiError> {
        match action {
            "inbox" => {
                self.authorize_read()?;
                let offset = query_param(self.query, "offset").map_or(Ok(0), |value| {
                    value
                        .parse::<usize>()
                        .map_err(|_| ApiError::invalid_param("offset 必须是非负整数"))
                })?;
                Ok(MailOperation::List { offset })
            }
            "templates" => {
                self.authorize_read()?;
                Ok(MailOperation::Templates)
            }
            "revoke" => {
                self.authorize_write()?;
                let request: OperatorMailTarget = parse_input(body, "邮件请求 JSON 无效")?;
                Ok(MailOperation::Revoke { id: request.id })
            }
            "preview" | "send" | "update" => {
                self.authorize_write()?;
                let OperatorMailBody {
                    id,
                    draft,
                    key,
                    digest,
                } = parse_input(body, "邮件请求 JSON 无效")?;
                match (action, id, key, digest) {
                    ("preview", None, None, None) => Ok(MailOperation::Preview(draft)),
                    ("send", None, Some(key), Some(digest)) => {
                        Ok(MailOperation::Send { draft, key, digest })
                    }
                    ("update", Some(id), Some(key), Some(digest)) => Ok(MailOperation::Update {
                        id,
                        draft,
                        key,
                        digest,
                    }),
                    _ => Err(ApiError::invalid_param("发送需要预览摘要与幂等键")),
                }
            }
            _ => Err(unknown_route()),
        }
    }
}
