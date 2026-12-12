//! The example plugin's hooks fire, through a `PluginSet` as the server builds them, on a zone with
//! a dead database.

use eq_plugin::PluginSet;
use eq_plugin::zone::Server;
use eq_plugin_example::Hello;
use rust_zone::client::Client;
use rust_zone::config::Config;
use rust_zone::db::Db;
use rust_zone::pod;
use rust_zone::structs::emu::ChannelMessage_Struct;

fn server_with_client() -> (Server, u16) {
    let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
    let mut s = Server::new(Config::default(), Db::none(), tx);
    let c = Client::new("127.0.0.1:1".parse().unwrap(), 0, &s.rules);
    let id = s.entity.add_client(c);
    (s, id)
}

fn channel_message(text: &str) -> Vec<u8> {
    let mut d = pod::to_vec(&pod::zeroed::<ChannelMessage_Struct>());
    d.extend_from_slice(text.as_bytes());
    d.push(0);
    d
}

#[tokio::test(flavor = "current_thread")]
async fn hello_answers_and_nothing_else_does() {
    let z = PluginSet::new().add(Hello).zone_hooks().unwrap().zone;
    let (mut s, id) = server_with_client();
    let op = eq_rof2::ops::OP_ChannelMessage;

    // another command, and another opcode: the hook does not handle them (the stock handler runs)
    assert!(
        !z.client_packet(&mut s, id, op, &channel_message("#help"))
            .await
    );
    assert!(
        !z.client_packet(&mut s, id, op, &channel_message("hello"))
            .await
    );
    assert!(
        !z.client_packet(
            &mut s,
            id,
            eq_rof2::ops::OP_Camp,
            &channel_message("#hello")
        )
        .await
    );
    assert!(s.entity.clients[&id].outbox.is_empty());

    assert!(
        z.client_packet(&mut s, id, op, &channel_message("#hello"))
            .await
    );
    let (sent, text) = &s.entity.clients[&id].outbox[0];
    assert_eq!(*sent, eq_rof2::ops::OP_SpecialMesg);
    assert!(String::from_utf8_lossy(text).contains("Hello from the example plugin."));

    // the log line is the only effect of a connect
    z.complete_connect(&mut s, id).await;
}

#[test]
fn the_plugin_registers_as_a_zone_plugin() {
    let info = PluginSet::new().add(Hello).plugins();
    assert_eq!(info[0].name, "hello");
    assert_eq!(info[0].layers, ["zone"]);
}
