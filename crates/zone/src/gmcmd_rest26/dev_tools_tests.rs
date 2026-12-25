/// Client::SetDevToolsEnabled: off writes `<account>-dev-tools-disabled` = "true", which the zone entry reads
/// back; on deletes it. Before, the menu switch lasted only for the session.
#[tokio::test]
async fn dev_tools_switch_is_kept_in_the_account_bucket() {
    use crate::itest::*;
    with_scratch(&[("data_buckets", "id = 0")], |db| async move {
        let (mut s, _rx) = server(0, db.clone(), vec![]);
        let mut c = crate::client::Client::new("127.0.0.1:0".parse().unwrap(), 0, &s.rules);
        c.account_id = 900_123;
        let id = s.entity.add_client(c);
        s.set_dev_tools_enabled(id, false).await;
        assert!(!s.entity.clients[&id].dev_tools_enabled);
        assert!(s.dev_tools_disabled(900_123).await);
        s.set_dev_tools_enabled(id, true).await;
        assert!(!s.dev_tools_disabled(900_123).await);
    })
    .await;
}
