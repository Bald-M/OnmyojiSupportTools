//! Pause notification by SMTP mail: settings, the sender and the stored authorization code.
//!
//! Only fixed fields leave the machine. Screenshots, device serials, addresses and ADB output
//! never go into a message.

use std::time::Duration;

use async_trait::async_trait;
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Mailbox, header::ContentType},
    transport::smtp::authentication::Credentials,
};
use serde::{Deserialize, Serialize};

use crate::device::AppError;

/// Longest time one SMTP delivery may take, including connect, TLS and login.
const SEND_TIMEOUT: Duration = Duration::from_secs(20);
pub const MAX_DELAY_MINUTES: u8 = 60;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum SmtpSecurity {
    /// TLS from the first byte, usually port 465.
    #[default]
    Tls,
    /// Plain connection upgraded with STARTTLS, usually port 587.
    StartTls,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotificationSettings {
    pub enabled: bool,
    pub smtp_host: String,
    pub smtp_port: u16,
    pub security: SmtpSecurity,
    /// Login account, also used as the sender address.
    pub username: String,
    pub recipient: String,
    /// Minutes a safety pause must last before the mail is sent.
    pub delay_minutes: u8,
}

impl Default for NotificationSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            smtp_host: String::new(),
            smtp_port: 465,
            security: SmtpSecurity::Tls,
            username: String::new(),
            recipient: String::new(),
            delay_minutes: 3,
        }
    }
}

impl NotificationSettings {
    pub fn validate(mut self) -> Result<Self, AppError> {
        self.smtp_host = self.smtp_host.trim().to_owned();
        self.username = self.username.trim().to_owned();
        self.recipient = self.recipient.trim().to_owned();
        if self.delay_minutes > MAX_DELAY_MINUTES {
            return Err(invalid(format!(
                "等待时间必须在 0 到 {MAX_DELAY_MINUTES} 分钟之间"
            )));
        }
        if self.enabled {
            self.require_complete()?;
        }
        Ok(self)
    }

    /// Every field a delivery needs, whether or not notifications are switched on.
    pub fn require_complete(&self) -> Result<(), AppError> {
        if self.smtp_host.is_empty() || self.smtp_host.chars().any(char::is_whitespace) {
            return Err(invalid("请填写有效的 SMTP 服务器地址"));
        }
        if self.smtp_port == 0 {
            return Err(invalid("SMTP 端口必须在 1 到 65535 之间"));
        }
        mailbox(&self.username, "登录账号")?;
        mailbox(&self.recipient, "收件邮箱")?;
        Ok(())
    }
}

fn invalid(message: impl Into<String>) -> AppError {
    AppError::new(
        "NOTIFICATION_SETTINGS_INVALID",
        message,
        "请检查暂停通知设置",
    )
}

fn mailbox(address: &str, field: &str) -> Result<Mailbox, AppError> {
    address
        .parse::<Mailbox>()
        .map_err(|_| invalid(format!("{field}不是有效的邮箱地址")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotificationMessage {
    pub subject: String,
    pub body: String,
}

pub struct PauseDetails<'a> {
    pub config_name: &'a str,
    pub reason: &'a str,
    pub page: Option<&'a str>,
    pub completed_runs: u32,
    pub target_runs: u32,
    pub paused_for: Duration,
}

pub fn pause_message(details: &PauseDetails<'_>) -> NotificationMessage {
    let minutes = details.paused_for.as_secs() / 60;
    NotificationMessage {
        subject: "OnmyojiSupportTools：活动任务已暂停".into(),
        body: format!(
            "活动任务已暂停，且在等待时间内没有恢复。\n\n\
             暂停原因：{}\n\
             活动配置：{}\n\
             当前页面：{}\n\
             完成次数：{} / {}\n\
             已暂停：约 {} 分钟\n\n\
             请回到电脑检查游戏画面，然后在 OnmyojiSupportTools 中恢复或停止任务。\n",
            details.reason,
            details.config_name,
            details.page.unwrap_or("未识别"),
            details.completed_runs,
            details.target_runs,
            minutes,
        ),
    }
}

pub fn test_message() -> NotificationMessage {
    NotificationMessage {
        subject: "OnmyojiSupportTools：测试邮件".into(),
        body: "这是一封测试邮件。收到它说明暂停通知的邮件设置可用。\n".into(),
    }
}

#[async_trait]
pub trait Notifier: Send + Sync {
    async fn send(
        &self,
        settings: &NotificationSettings,
        password: &str,
        message: &NotificationMessage,
    ) -> Result<(), AppError>;
}

pub struct SmtpNotifier;

#[async_trait]
impl Notifier for SmtpNotifier {
    async fn send(
        &self,
        settings: &NotificationSettings,
        password: &str,
        message: &NotificationMessage,
    ) -> Result<(), AppError> {
        settings.require_complete()?;
        let email = Message::builder()
            .from(mailbox(&settings.username, "登录账号")?)
            .to(mailbox(&settings.recipient, "收件邮箱")?)
            .subject(&message.subject)
            .header(ContentType::TEXT_PLAIN)
            .body(message.body.clone())
            .map_err(|error| send_error(format!("无法生成邮件：{error}")))?;
        let builder = match settings.security {
            SmtpSecurity::Tls => AsyncSmtpTransport::<Tokio1Executor>::relay(&settings.smtp_host),
            SmtpSecurity::StartTls => {
                AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&settings.smtp_host)
            }
        }
        .map_err(|error| send_error(format!("SMTP 服务器设置无效：{error}")))?;
        let transport = builder
            .port(settings.smtp_port)
            .credentials(Credentials::new(
                settings.username.clone(),
                password.to_owned(),
            ))
            .timeout(Some(SEND_TIMEOUT))
            .build();
        match tokio::time::timeout(SEND_TIMEOUT, transport.send(email)).await {
            Ok(Ok(_)) => Ok(()),
            Ok(Err(error)) if error.status().is_some_and(|code| code.to_string() == "535") => {
                Err(AppError::new(
                    "NOTIFICATION_SEND_FAILED",
                    "SMTP 登录失败",
                    "请确认登录账号和授权码，并在邮箱设置中开启 SMTP 服务",
                ))
            }
            Ok(Err(error)) => Err(send_error(format!("邮件发送失败：{error}"))),
            Err(_) => Err(send_error("连接 SMTP 服务器超时")),
        }
    }
}

fn send_error(message: impl Into<String>) -> AppError {
    AppError::new(
        "NOTIFICATION_SEND_FAILED",
        message,
        "请检查网络、SMTP 服务器、端口和加密方式",
    )
}

/// Where the SMTP authorization code is kept. It is never written to `config.json`.
pub trait SecretStore: Send + Sync {
    fn read(&self) -> Result<Option<String>, AppError>;
    fn write(&self, secret: &str) -> Result<(), AppError>;
    fn delete(&self) -> Result<(), AppError>;
}

pub fn system_secret_store() -> std::sync::Arc<dyn SecretStore> {
    #[cfg(all(target_os = "windows", not(test)))]
    {
        std::sync::Arc::new(credential_manager::CredentialManagerStore)
    }
    #[cfg(any(not(target_os = "windows"), test))]
    {
        std::sync::Arc::new(MemorySecretStore::default())
    }
}

/// Keeps the code for this run only. Used by tests and by non-Windows development builds.
#[cfg(any(not(target_os = "windows"), test))]
#[derive(Default)]
pub struct MemorySecretStore(std::sync::Mutex<Option<String>>);

#[cfg(any(not(target_os = "windows"), test))]
impl SecretStore for MemorySecretStore {
    fn read(&self) -> Result<Option<String>, AppError> {
        Ok(self.0.lock().expect("secret lock").clone())
    }

    fn write(&self, secret: &str) -> Result<(), AppError> {
        *self.0.lock().expect("secret lock") = Some(secret.to_owned());
        Ok(())
    }

    fn delete(&self) -> Result<(), AppError> {
        *self.0.lock().expect("secret lock") = None;
        Ok(())
    }
}

#[cfg(all(target_os = "windows", not(test)))]
mod credential_manager {
    use std::{ffi::c_void, ptr};

    use windows_sys::Win32::{
        Foundation::{ERROR_NOT_FOUND, GetLastError},
        Security::Credentials::{
            CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC, CREDENTIALW, CredDeleteW, CredFree,
            CredReadW, CredWriteW,
        },
    };

    use super::SecretStore;
    use crate::device::AppError;

    const TARGET: &str = "OnmyojiSupportTools/smtp-notification";

    fn target() -> Vec<u16> {
        TARGET.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn credential_error(action: &str) -> AppError {
        // Only the Win32 error code is kept; the secret never appears in the message.
        let code = unsafe { GetLastError() };
        AppError::new(
            "NOTIFICATION_CREDENTIAL_FAILED",
            format!("无法{action}邮件授权码（Windows 错误 {code}）"),
            "请在 Windows 凭据管理器中检查该凭据，或重新保存授权码",
        )
    }

    pub struct CredentialManagerStore;

    impl SecretStore for CredentialManagerStore {
        fn read(&self) -> Result<Option<String>, AppError> {
            let target = target();
            let mut credential: *mut CREDENTIALW = ptr::null_mut();
            // SAFETY: `target` is NUL-terminated and outlives the call; on success the
            // returned buffer is freed with `CredFree` below.
            let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut credential) };
            if ok == 0 {
                if unsafe { GetLastError() } == ERROR_NOT_FOUND {
                    return Ok(None);
                }
                return Err(credential_error("读取"));
            }
            // SAFETY: `CredReadW` succeeded, so `credential` points to a valid CREDENTIALW
            // whose blob holds `CredentialBlobSize` bytes; an empty blob may be a null pointer.
            let bytes = unsafe {
                let credential = &*credential;
                if credential.CredentialBlobSize == 0 || credential.CredentialBlob.is_null() {
                    Vec::new()
                } else {
                    std::slice::from_raw_parts(
                        credential.CredentialBlob,
                        credential.CredentialBlobSize as usize,
                    )
                    .to_vec()
                }
            };
            unsafe { CredFree(credential as *const c_void) };
            match String::from_utf8(bytes) {
                Ok(secret) if secret.is_empty() => Ok(None),
                Ok(secret) => Ok(Some(secret)),
                Err(_) => Err(AppError::new(
                    "NOTIFICATION_CREDENTIAL_FAILED",
                    "保存的邮件授权码无法读取",
                    "请重新填写授权码并保存",
                )),
            }
        }

        fn write(&self, secret: &str) -> Result<(), AppError> {
            let mut target = target();
            let mut blob = secret.as_bytes().to_vec();
            let credential = CREDENTIALW {
                Type: CRED_TYPE_GENERIC,
                TargetName: target.as_mut_ptr(),
                CredentialBlobSize: blob.len() as u32,
                CredentialBlob: blob.as_mut_ptr(),
                Persist: CRED_PERSIST_LOCAL_MACHINE,
                ..unsafe { std::mem::zeroed() }
            };
            // SAFETY: every pointer in `credential` refers to a live local buffer.
            let ok = unsafe { CredWriteW(&credential, 0) };
            if ok == 0 {
                return Err(credential_error("保存"));
            }
            Ok(())
        }

        fn delete(&self) -> Result<(), AppError> {
            let target = target();
            // SAFETY: `target` is NUL-terminated and outlives the call.
            let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
            if ok == 0 && unsafe { GetLastError() } != ERROR_NOT_FOUND {
                return Err(credential_error("删除"));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn complete() -> NotificationSettings {
        NotificationSettings {
            enabled: true,
            smtp_host: " smtp.example.com ".into(),
            username: "sender@example.com".into(),
            recipient: "me@example.com".into(),
            ..NotificationSettings::default()
        }
    }

    #[test]
    fn disabled_settings_may_be_incomplete() {
        let settings = NotificationSettings::default().validate().unwrap();
        assert!(!settings.enabled);
    }

    #[test]
    fn enabled_settings_must_be_complete_and_are_trimmed() {
        assert_eq!(complete().validate().unwrap().smtp_host, "smtp.example.com");
        for broken in [
            NotificationSettings {
                smtp_host: String::new(),
                ..complete()
            },
            NotificationSettings {
                smtp_port: 0,
                ..complete()
            },
            NotificationSettings {
                username: "not-an-address".into(),
                ..complete()
            },
            NotificationSettings {
                recipient: String::new(),
                ..complete()
            },
            NotificationSettings {
                delay_minutes: MAX_DELAY_MINUTES + 1,
                ..complete()
            },
        ] {
            assert_eq!(
                broken.validate().unwrap_err().code,
                "NOTIFICATION_SETTINGS_INVALID"
            );
        }
    }

    #[test]
    fn pause_message_carries_only_the_fixed_fields() {
        let message = pause_message(&PauseDetails {
            config_name: "绘卷循环",
            reason: "等待页面状态转换超时",
            page: Some("失败结算"),
            completed_runs: 4,
            target_runs: 30,
            paused_for: Duration::from_secs(190),
        });
        assert_eq!(message.subject, "OnmyojiSupportTools：活动任务已暂停");
        assert!(message.body.contains("暂停原因：等待页面状态转换超时"));
        assert!(message.body.contains("活动配置：绘卷循环"));
        assert!(message.body.contains("当前页面：失败结算"));
        assert!(message.body.contains("完成次数：4 / 30"));
        assert!(message.body.contains("已暂停：约 3 分钟"));
    }
}
