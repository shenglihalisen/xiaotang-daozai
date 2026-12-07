use super::*;
use crate::{app::{Cmd,MAIL_PAGE},mail::{self,Account,Item,Provider}};

#[test]
fn mail_module_closes_reader_and_clears_pending_requests() {
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let account=Account{email:"reader@qq.com".into(),provider:Provider::Qq,custom:None,enabled:true,use_windows_proxy:false};
    let item=Item{
        account:account.email.clone(),from:"发件人".into(),subject:"测试邮件".into(),uid:42,
        time:"09:41".into(),received_unix:None,code:Some("482913".into()),html:"".into(),
        summary:"邮件正文".into(),links:vec![],meeting:None,
    };
    h.app.mail.accounts.push(account.clone());
    h.app.mail_event(mail::Event::Mail{item:item.clone(),new:false});
    h.app.mail_open_reader(&item);
    h.app.mail.open_uid=Some((account.email.clone(),item.uid));
    h.app.mail.testing=Some(account.email.clone());
    h.app.mail.note="正在测试连接…".into();
    h.app.mail.form.open=true;
    h.app.mail.form.password="临时授权码".into();
    h.app.mail.manage.pending.insert(account.email.clone());
    h.app.mail.manage.auto_read=Some((account.email.clone(),item.uid));
    h.app.mail.manage.next_refresh=600.0;
    h.app.pending.push(Cmd::MailTest(account.clone(),"临时授权码".into()));
    h.app.pending.push(Cmd::MailSync);

    h.app.set_page_visible(MAIL_PAGE,false);
    assert!(h.app.mail.reading.is_none() && !h.app.mail.reader_focus);
    assert!(h.app.mail.open_uid.is_none() && h.app.mail.testing.is_none());
    assert!(h.app.mail.note.is_empty() && !h.app.mail.form.open && h.app.mail.form.password.is_empty());
    assert!(h.app.mail.manage.pending.is_empty() && h.app.mail.manage.auto_read.is_none());
    assert_eq!(h.app.mail.manage.next_refresh,0.0);
    assert!(!h.app.pending.iter().any(|cmd|matches!(cmd,Cmd::MailTest(..)|Cmd::MailSync)));
    h.app.mail_event(mail::Event::Test{account:account.email.clone(),ok:true,note:String::new()});
    h.app.mail_open_reader(&item);
    assert!(h.app.mail.note.is_empty() && h.app.mail.reading.is_none());

    h.app.set_page_visible(MAIL_PAGE,true);
    assert_eq!(h.app.mail.recent[0].uid,item.uid,"关闭模块时保留邮件历史");
    h.app.mail_open_reader(&item);
    assert_eq!(h.app.mail.reading.as_ref().map(|m|m.uid),Some(item.uid));
}

#[test]
fn mail_module_hides_its_bell_and_keeps_other_notifications() {
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let account=Account{email:"bell@qq.com".into(),provider:Provider::Qq,custom:None,enabled:true,use_windows_proxy:false};
    let item=Item{
        account:account.email.clone(),from:"发件人".into(),subject:"新邮件".into(),uid:1,
        time:"09:41".into(),received_unix:None,code:None,html:"".into(),
        summary:"".into(),links:vec![],meeting:None,
    };
    h.app.mail.accounts.push(account);
    h.app.t=100.0;
    h.app.notification_bell_at=99.0;
    h.app.notification_bell_until=101.0;
    h.app.mail_event(mail::Event::Mail{item:item.clone(),new:true});
    assert_eq!(h.app.notification_bell(),Some(100.0));

    h.app.set_page_visible(MAIL_PAGE,false);
    assert_eq!(h.app.notification_bell(),Some(99.0),"已有的独立提醒不受影响");
    h.app.t=102.0;
    assert!(h.app.notification_bell().is_none(),"关闭邮箱后只收到邮件的铃铛应消失");
    h.app.set_page_visible(MAIL_PAGE,true);
    assert!(h.app.notification_bell().is_none(),"重新开启后不恢复关闭前的铃铛");
    h.app.mail_event(mail::Event::Mail{item:Item{uid:2,..item},new:true});
    assert_eq!(h.app.notification_bell(),Some(102.0));
}

#[test]
fn island_compose_opens_closes_and_keeps_draft() {
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let account=Account{email:"compose@qq.com".into(),provider:Provider::Qq,custom:None,enabled:true,use_windows_proxy:false};
    h.app.mail.accounts.push(account);
    h.app.set_page_visible(MAIL_PAGE,true);

    // 打开：面板存在，焦点落在收件人（空的时候）。
    h.app.mail_compose_begin();
    let state=h.app.mail.compose.as_ref().expect("写信面板应打开");
    assert_eq!(state.focus,0,"收件人为空时先聚焦收件人");
    assert!(state.need_focus,"打开时应请求一次焦点");
    assert!(!state.sending&&!state.confirm);

    // 填内容并落盘草稿（面板每帧调的就是这个函数）。
    {
        let state=h.app.mail.compose.as_mut().unwrap();
        state.to="someone@example.com".into();
        state.subject="测试主题".into();
        state.body="这是正文。".into();
    }
    {
        let state=h.app.mail.compose.as_ref().unwrap();
        crate::mail_compose::save_draft_throttled(&state.to,&state.subject,&state.body,1_000_000.0);
    }

    // 关闭面板。
    h.app.mail_compose_close();
    assert!(h.app.mail.compose.is_none(),"关闭后面板应消失");

    // 重新打开：从草稿恢复。
    h.app.mail_compose_begin();
    let state=h.app.mail.compose.as_ref().unwrap();
    assert_eq!(state.to,"someone@example.com","重开应带回收件人草稿");
    assert_eq!(state.body,"这是正文。","重开应带回正文草稿");
    h.app.mail_compose_close();
    crate::mail_compose::discard_draft();
}

#[test]
fn closing_mail_module_drops_compose_panel() {
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let account=Account{email:"drop@qq.com".into(),provider:Provider::Qq,custom:None,enabled:true,use_windows_proxy:false};
    h.app.mail.accounts.push(account);
    h.app.set_page_visible(MAIL_PAGE,true);
    h.app.mail_compose_begin();
    assert!(h.app.mail.compose.is_some());
    h.app.set_page_visible(MAIL_PAGE,false);
    assert!(h.app.mail.compose.is_none(),"关闭邮箱模块应连带收起写信面板");
}

#[test]
fn compose_panel_uses_more_height_than_the_plain_mail_page() {
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let account=Account{email:"height@qq.com".into(),provider:Provider::Qq,custom:None,enabled:true,use_windows_proxy:false};
    h.app.mail.accounts.push(account);
    h.app.set_page_visible(MAIL_PAGE,true);
    h.app.page=crate::app::MAIL_PAGE;
    h.app.open=true;
    let plain=h.app.expanded_height();
    h.app.mail_compose_begin();
    let composing=h.app.expanded_height();
    assert!(composing>plain,"写信面板要比普通邮件页高，否则正文没地方写");
    assert_eq!(composing,236.0);
}

#[test]
fn oauth_account_does_not_demand_an_app_password() {
    let _g=ENV_LOCK.lock().unwrap_or_else(|e|e.into_inner());
    let mut h=H::new();
    let email="oauth-test@outlook.com";
    // 造一个已授权的微软账号：账号表 + OAuth 名单都有它。
    h.app.mail.accounts.push(Account{
        email:email.into(),provider:Provider::Microsoft,custom:None,enabled:true,use_windows_proxy:false,
    });
    h.app.settings.outlook_oauth_accounts.push(email.into());
    h.app.settings.save();

    let account=&h.app.mail.accounts[0];
    // 关键：已授权账号的 endpoint() 必须放行，而不是报「需要 OAuth」。
    assert!(account.oauth_account(),"应识别为 OAuth 账号");
    assert!(account.endpoint().is_ok(),"已授权的微软账号 endpoint 应可用");

    // 没有授权码也不该要求填：credential() 走令牌路径，缺令牌时报的是令牌相关的错，
    // 不是「请先填授权码」。
    let error=crate::mail::net::credential(account).unwrap_err();
    assert!(error.contains("授权令牌")||error.contains("token")||error.contains("Outlook"),
        "缺令牌时应提示重新登录，而不是要求填授权码：{error}");
    assert!(!error.contains("请先填授权码"),"OAuth 账号不该被要求填授权码：{error}");
}
