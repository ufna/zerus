//! Exercise the wire format against a loopback Bot API, with a synthetic bot.
use super::*;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

fn exchange(listener: &TcpListener, route: &str, status: u16, reply: &[u8]) -> Vec<u8> {
    let (mut socket, _) = listener.accept().unwrap();
    socket
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    let mut reader = BufReader::new(&socket);
    let mut lines = reader.by_ref().lines().map(|line| line.unwrap());
    assert_eq!(lines.next().unwrap(), format!("{route} HTTP/1.1"));
    let mut size = 0;
    for line in lines.take_while(|line| !line.is_empty()) {
        if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            size = value.trim().parse::<usize>().unwrap();
        }
    }
    let mut body = vec![0; size];
    reader.read_exact(&mut body).unwrap();
    write!(
        socket,
        "HTTP/1.1 {status} Response\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",
        reply.len()
    )
    .unwrap();
    socket.write_all(reply).unwrap();
    body
}

fn loopback() -> (TcpListener, Telegram) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let api = Telegram {
        bot_id: 1,
        token: "1:fixture".into(),
        origin,
        agent: ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(5)))
            .http_status_as_error(false)
            .build()
            .new_agent(),
    };
    (listener, api)
}

#[test]
fn temporary_forum_checks_back_off_without_replaying_unknown_topic_creation() {
    use crate::messaging::topics::TopicError;
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let route = "POST /bot1:fixture/getChat";
        exchange(&listener, route, 502, b"");
        exchange(
            &listener,
            route,
            429,
            br#"{"ok":false,"error_code":429,"parameters":{"retry_after":37}}"#,
        );
        exchange(&listener, route, 403, br#"{"ok":false,"error_code":403}"#);
        exchange(&listener, "POST /bot1:fixture/createForumTopic", 502, b"");
    });
    assert_eq!(
        api.check_forum(-5),
        Err(TopicError::Retry(UNAVAILABLE, Duration::ZERO))
    );
    assert_eq!(
        api.check_forum(-5),
        Err(TopicError::Retry(RATE_LIMIT, Duration::from_secs(37)))
    );
    assert!(matches!(api.check_forum(-5), Err(TopicError::Stop(_))));
    let failure = api.create_topic(-5, "Review").unwrap_err();
    assert!(matches!(TopicError::from(failure), TopicError::Stop(_)));
    server.join().unwrap();
}

#[test]
fn photo_roundtrip_keeps_bytes_and_caption_on_document_fallback() {
    let (listener, api) = loopback();
    let png = b"\x89PNG\r\n\x1a\n\x00\xff";
    let caption = "Описание 📷";
    let server = std::thread::spawn(move || {
        let request = exchange(
            &listener,
            "POST /bot1:fixture/getFile",
            200,
            br#"{"ok":true,"result":{"file_path":"photos/sample.png","file_size":10}}"#,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&request).unwrap(),
            json!({"file_id":"original"})
        );
        exchange(
            &listener,
            "GET /file/bot1:fixture/photos/sample.png",
            200,
            png,
        );
        let receipt = br#"{"ok":true,"result":{"message_id":12,"chat":{"id":-5}}}"#;
        for (method, field, status, reply) in [
            (
                "sendPhoto",
                "photo",
                400,
                br#"{"ok":false,"error_code":400}"#.as_slice(),
            ),
            ("sendDocument", "document", 200, receipt.as_slice()),
        ] {
            let body = exchange(
                &listener,
                &format!("POST /bot1:fixture/{method}"),
                status,
                reply,
            );
            let text = String::from_utf8_lossy(&body);
            assert!(text.contains(&format!("name=\"{field}\"; filename=\"screen.png\"")));
            assert!(text.contains(caption));
            assert!(body.windows(png.len()).any(|bytes| bytes == png));
        }
        let request = exchange(
            &listener,
            "POST /bot1:fixture/sendRichMessage",
            200,
            receipt,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&request).unwrap()["rich_message"]["markdown"],
            "**done**"
        );
    });
    let attachment = api
        .download(&RemoteFile {
            voice_seconds: None,
            id: "original".into(),
            name: "screen.png".into(),
            size: None,
        })
        .unwrap();
    assert_eq!(attachment.mime, "image/png");
    assert_eq!(&*attachment.bytes, png);
    assert!(api
        .post_files(Address::Group(-5), &[attachment], caption.into())
        .is_ok());
    assert!(api.post(Address::Group(-5), "**done**".into()).is_ok());
    server.join().unwrap();
}

#[test]
fn final_activity_reply_posts_local_png_once_as_a_photo_with_caption() {
    use super::super::{
        activity::{Cursor, Files, Identity, Page},
        reply_files, Selection,
    };
    let identity = Identity {
        machine: "machine".into(),
        launch: None,
        selection: Selection {
            computer: String::new(),
            session: "session".into(),
            run: "run".into(),
            conversation: "thread".into(),
        },
    };
    let text =
        "📷 **Скриншот** `Zerus`\n\n![Screen](shots/screen.png)\n[Preview](shots/screen.png)";
    let page = Page::parse(
        &json!({"agent":"codex","cursor":1,"events":[
            {"run_id":"run","type":"Stop","seq":1,"message_text":text}
        ]}),
        "run",
        "thread",
    )
    .unwrap();
    let item = page
        .outgoing(&mut Cursor::default(), None)
        .unwrap()
        .unwrap();
    let Some(Files::Reply(files)) = item.files else {
        panic!("missing reply image")
    };
    assert_eq!(files.len(), 1);
    let png = include_bytes!("../../../icons/32x32.png");
    let file = Attachment {
        name: "screen.png".into(),
        mime: "image/png".into(),
        bytes: png[..].into(),
        reference: String::new(),
    };
    let receipt = json!({"request_id":"request","name":"fixture","conversation_id":"thread","run_id":"run",
        "requested_path":"shots/screen.png","file_name":"screen.png","sha256":reply_files::digest(&file),
        "bytes":png.len(),"data_base64":json!(file)["data_base64"]});
    let image = reply_files::decode(
        &serde_json::to_vec(&receipt).unwrap(),
        &identity,
        "fixture",
        "run",
        &files[0],
        "request",
    )
    .unwrap();
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let body = exchange(
            &listener,
            "POST /bot1:fixture/sendPhoto",
            200,
            br#"{"ok":true,"result":{"message_id":12,"chat":{"id":-5}}}"#,
        );
        let text = String::from_utf8_lossy(&body);
        assert!(text.contains("name=\"photo\"; filename=\"screen.png\""));
        assert!(text.contains("name=\"caption\"\r\n\r\n📷 Скриншот Zerus\r\n"));
        let entities = json!([
            {"type":"bold","offset":3,"length":8},
            {"type":"code","offset":12,"length":5}
        ]);
        assert!(text.contains(&format!("name=\"caption_entities\"\r\n\r\n{entities}\r\n")));
        assert!(!text.contains("shots/"));
        assert!(body.windows(png.len()).any(|part| part == png));
    });
    assert!(api
        .post_files(
            Address::Group(-5),
            std::slice::from_ref(&image),
            api.caption(&item.text).into()
        )
        .is_ok());
    server.join().unwrap();
}

#[test]
fn activity_bitmap_and_webp_are_delivered_as_photos_and_gif_as_animation() {
    use image::{DynamicImage, ImageFormat};
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        for method in ["sendPhoto", "sendPhoto", "sendAnimation"] {
            let body = exchange(
                &listener,
                &format!("POST /bot1:fixture/{method}"),
                200,
                br#"{"ok":true,"result":{"message_id":12,"chat":{"id":-5}}}"#,
            );
            let text = String::from_utf8_lossy(&body);
            if method == "sendPhoto" {
                assert!(text.contains("name=\"photo\"; filename=\"shot.png\""));
                assert!(body.windows(8).any(|b| b == b"\x89PNG\r\n\x1a\n"));
            } else {
                assert!(text.contains("name=\"animation\"; filename=\"shot.gif\""));
            }
        }
    });
    for (ext, format) in [
        ("bmp", ImageFormat::Bmp),
        ("webp", ImageFormat::WebP),
        ("gif", ImageFormat::Gif),
    ] {
        let mut bytes = std::io::Cursor::new(Vec::new());
        DynamicImage::new_rgba8(8, 4)
            .write_to(&mut bytes, format)
            .unwrap();
        let data = bytes.into_inner();
        let file = Attachment {
            name: format!("shot.{ext}"),
            mime: zerus_client_core::attachments::sniff(&data),
            bytes: data.into(),
            reference: String::new(),
        };
        assert!(api
            .post_files(
                Address::Group(-5),
                std::slice::from_ref(&file),
                "preview".into()
            )
            .is_ok());
    }
    server.join().unwrap();
}

#[test]
fn typing_is_a_transient_action_and_respects_the_provider_cooldown() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        for (status, reply) in [
            (200, br#"{"ok":true,"result":true}"#.as_slice()),
            (
                429,
                br#"{"ok":false,"error_code":429,"parameters":{"retry_after":33}}"#.as_slice(),
            ),
        ] {
            let body = exchange(
                &listener,
                "POST /bot1:fixture/sendChatAction",
                status,
                reply,
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"chat_id":-5,"action":"typing"})
            );
        }
    });
    assert_eq!(api.typing(Address::Group(-5)), Duration::from_secs(4));
    assert_eq!(api.typing(Address::Group(-5)), Duration::from_secs(33));
    server.join().unwrap();
}

#[test]
fn owner_label_and_formatted_body_stay_bold_in_both_languages() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let ok = br#"{"ok":true,"result":{"message_id":12,"chat":{"id":-5}}}"#;
        for label in ["You via Zerus", "Вы через Zerus"] {
            let text = format!("👤 {label}\nПривет! 👋");
            let body = exchange(&listener, "POST /bot1:fixture/sendMessage", 200, ok);
            let posted: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(posted["text"], text);
            let entities =
                json!([{"type":"bold","offset":3,"length":label.encode_utf16().count()}]);
            assert_eq!(posted["entities"], entities);
            let rich = exchange(
                &listener,
                "POST /bot1:fixture/sendRichMessage",
                400,
                br#"{"ok":false,"error_code":400}"#,
            );
            let markdown: Value = serde_json::from_slice(&rich).unwrap();
            assert_eq!(
                markdown["rich_message"]["markdown"],
                format!("**👤 {label}**\n**body**")
            );
            let body = exchange(&listener, "POST /bot1:fixture/sendMessage", 200, ok);
            let fallback: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(
                fallback["entities"],
                json!([entities[0], {"type":"bold", "offset":4+label.encode_utf16().count(), "length":4}])
            );
            assert_eq!(fallback["text"], format!("👤 {label}\nbody"));
            let body = exchange(&listener, "POST /bot1:fixture/sendDocument", 200, ok);
            let form = String::from_utf8_lossy(&body);
            assert!(form.contains(&format!("name=\"caption\"\r\n\r\n{text}\r\n")));
            assert!(form.contains(&format!("name=\"caption_entities\"\r\n\r\n{entities}\r\n")));
            let body = exchange(&listener, "POST /bot1:fixture/sendMessage", 200, ok);
            let agent: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(agent["text"], text);
            assert!(agent.get("entities").is_none());
        }
    });
    for russian in [false, true] {
        let label =
            crate::native_text::render_in(&zerus_client_core::text!("You via Zerus"), russian);
        let text = format!("👤 {label}\nПривет! 👋");
        let formatted = format!("👤 {label}\n**body**");
        let owner = Part {
            link: None,
            text: &text,
            heading: true,
            update: false,
        };
        assert_eq!(api.post(Address::Group(-5), owner).ok(), Some(text.len()));
        assert_eq!(
            api.post(
                Address::Group(-5),
                Part {
                    link: None,
                    text: &formatted,
                    heading: true,
                    update: false,
                }
            )
            .ok(),
            Some(formatted.len())
        );
        let file = Attachment {
            name: "report.txt".into(),
            mime: "text/plain".into(),
            bytes: vec![1, 2].into(),
            reference: String::new(),
        };
        assert!(api
            .post_files(Address::Group(-5), std::slice::from_ref(&file), owner)
            .is_ok());
        assert_eq!(
            api.post(Address::Group(-5), text.as_str().into()).ok(),
            Some(text.len())
        );
    }
    server.join().unwrap();
}

#[test]
fn forum_admin_check_creation_files_typing_and_formatted_fallback_keep_the_same_thread() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let request = |method: &str, status, reply: &[u8]| {
            let bytes = exchange(
                &listener,
                &format!("POST /bot1:fixture/{method}"),
                status,
                reply,
            );
            serde_json::from_slice::<Value>(&bytes).unwrap()
        };
        let group = br#"{"ok":true,"result":{"id":-5,"is_forum":true,"type":"supergroup"}}"#;
        for allowed in [false, true] {
            assert_eq!(request("getChat", 200, group), json!({"chat_id":-5}));
            let member = json!({"ok":true,"result":{"status":"administrator","user":{"id":1},"can_manage_topics":allowed}});
            assert_eq!(
                request("getChatMember", 200, member.to_string().as_bytes()),
                json!({"chat_id":-5,"user_id":1})
            );
        }
        let receipt =
            br#"{"ok":true,"result":{"message_id":51,"message_thread_id":42,"chat":{"id":-5}}}"#;
        assert_eq!(
            request(
                "createForumTopic",
                200,
                br#"{"ok":true,"result":{"message_thread_id":42}}"#
            ),
            json!({"chat_id":-5,"name":"Design: Review"})
        );
        assert_eq!(
            request("editForumTopic", 200, br#"{"ok":true,"result":true}"#),
            json!({"chat_id":-5,"message_thread_id":42,"name":"Design: Final"})
        );
        for body in [
            request("sendChatAction", 200, br#"{"ok":true,"result":true}"#),
            request("sendRichMessage", 400, br#"{"ok":false,"error_code":400}"#),
            request("sendMessage", 200, receipt),
        ] {
            assert_eq!(body["chat_id"], -5);
            assert_eq!(body["message_thread_id"], 42);
        }
        let doc = exchange(&listener, "POST /bot1:fixture/sendDocument", 200, receipt);
        assert!(String::from_utf8_lossy(&doc).contains("name=\"message_thread_id\"\r\n\r\n42\r\n"));
        request(
            "sendMessage",
            200,
            br#"{"ok":true,"result":{"message_id":52,"message_thread_id":43,"chat":{"id":-5}}}"#,
        );
    });
    assert!(api.check_forum(-5).is_err());
    api.check_forum(-5).unwrap();
    let thread = api.create_topic(-5, "Design: Review").unwrap();
    assert!(matches!(
        api.edit_topic(-5, thread, "Design: Final"),
        TopicEdit::Confirmed
    ));
    let target = Address::Topic { group: -5, thread };
    assert_eq!(api.typing(target), Duration::from_secs(4));
    assert!(api.post(target, "**done**".into()).is_ok());
    let file = Attachment {
        name: "notes.txt".into(),
        mime: "text/plain".into(),
        bytes: b"notes"[..].into(),
        reference: String::new(),
    };
    assert!(api
        .post_files(target, std::slice::from_ref(&file), "".into())
        .is_ok());
    assert!(matches!(
        api.post(target, "plain".into()),
        Err(PostFailure::Unknown(_))
    ));
    server.join().unwrap();
}

#[test]
fn native_account_picker_and_live_administrator_checks_are_bound_to_exact_ids() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let body = exchange(
            &listener,
            "POST /bot1:fixture/sendMessage",
            200,
            br#"{"ok":true,"result":{}}"#,
        );
        let message: Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(message["chat_id"], 7);
        let picker = &message["reply_markup"]["keyboard"][0][0]["request_users"];
        assert_eq!(
            *picker,
            json!({"request_id":-45,"max_quantity":1,"user_is_bot":false,"request_username":true,"request_name":true})
        );
        for (id, status) in [
            (1, "administrator"),
            (8, "creator"),
            (1, "administrator"),
            (8, "member"),
        ] {
            let reply =
                json!({"ok":true,"result":{"user":{"id":id,"is_bot":id==1},"status":status}});
            let body = exchange(
                &listener,
                "POST /bot1:fixture/getChatMember",
                200,
                reply.to_string().as_bytes(),
            );
            assert_eq!(
                serde_json::from_slice::<Value>(&body).unwrap(),
                json!({"chat_id":-5,"user_id":id})
            );
        }
    });
    api.request_user(7, -45).unwrap();
    api.check_admin(-5, 8).unwrap();
    assert!(api.check_admin(-5, 8).is_err());
    server.join().unwrap();
}

#[test]
fn manual_forwards_keep_origin_but_never_pair_manage_or_impersonate() {
    let mut u = json!({"message":{"chat":{"type":"supergroup","id":-3,"is_forum":true},
        "message_thread_id":42,"is_topic_message":true,"message_id":50,"date":100,
        "from":{"id":8,"is_bot":false},"text":"test"}});
    for (source, expected) in [
        (
            json!({"type":"user","sender_user":{"username":"author","id":7}}),
            "@author",
        ),
        (
            json!({"type":"hidden_user","sender_user_name":"Unknown"}),
            "Unknown",
        ),
        (json!({"type":"channel","chat":{"title":"News"}}), "News"),
        (
            json!({"type":"chat","sender_chat":{"title":"Team"}}),
            "Team",
        ),
    ] {
        u["message"]["forward_origin"] = source;
        assert!(
            matches!(decode(&u),Some(Event::Message{actor:8,forward:Some(label),..}) if label==expected)
        );
    }
    u["message"]["is_automatic_forward"] = json!(true);
    assert!(decode(&u).is_none());
    u["message"]["is_automatic_forward"] = Value::Null;
    u["message"]["text"] = json!(format!("/start {}", "a".repeat(32)));
    assert!(decode(&u).is_none());
    u["message"]["text"] = json!("/allow");
    u["message"]["reply_to_message"] = json!({"chat":{"id":-3},"is_topic_message":true,"message_thread_id":42,"from":{"id":9,"is_bot":false}});
    assert!(decode(&u).is_none());
    u["message"]["forward_origin"] = Value::Null;
    assert!(matches!(decode(&u),Some(Event::Manage(m)) if m.actor==8 && m.target.id==9));
    u["message"]["reply_to_message"]["message_thread_id"] = json!(43);
    assert!(decode(&u).is_none());
    u["message"]["reply_to_message"]["message_thread_id"] = json!(42);
    u["message"]["reply_to_message"]["forward_origin"] = json!({"type":"user"});
    assert!(decode(&u).is_none());

    let mut p = json!({"message":{"chat":{"type":"private","id":7},"from":{"id":7,"is_bot":false},
        "users_shared":{"request_id":-5,"users":[{"user_id":8,"username":"other"}]}}});
    assert!(
        matches!(decode(&p), Some(Event::SharedUser{actor:7,request:-5,person}) if person.id==8 && person.name=="@other")
    );
    p["message"]["forward_date"] = json!(23);
    assert!(decode(&p).is_none());
}

#[test]
fn one_silent_topic_card_is_edited_acknowledged_and_deleted() {
    use crate::messaging::collect::{Action, Card};
    let (listener, api) = loopback();
    let chat = Address::Topic {
        group: -20,
        thread: 19,
    };
    let ticket = "a".repeat(32);
    let value = format!("z1:{ticket}:hold");
    let query = json!({"id":"query","data":value,"from":{"id":7,"is_bot":false},"message":{
        "chat":{"id":-20,"type":"supergroup","is_forum":true},"message_id":50,
        "message_thread_id":19,"is_topic_message":true,"from":{"is_bot":true,"id":1}
    }});
    let source = json!({"chat":{"id":-20,"type":"supergroup","is_forum":true},"from":{"id":7,"is_bot":false},
        "date":100,"message_id":49,"message_thread_id":19,"is_topic_message":true,"media_group_id":"album",
        "photo":[{"file_id":"fixture","width":10,"height":10}]});
    let updates = json!({"ok":true,"result":[{"update_id":4,"message":source},{"update_id":5,"callback_query":query}]});
    let server = std::thread::spawn(move || {
        let body = |name: &str, response: Value| -> Value {
            let bytes = exchange(
                &listener,
                &format!("POST /bot1:fixture/{name}"),
                200,
                response.to_string().as_bytes(),
            );
            serde_json::from_slice(&bytes).unwrap()
        };
        let ok = json!({"ok":true,"result":true});
        let poll = body("getUpdates", updates);
        assert_eq!(
            poll["allowed_updates"],
            json!(["message", "callback_query"])
        );
        let send = body(
            "sendMessage",
            json!({"ok":true,"result":{"message_id":50,"message_thread_id":19,"chat":{"id":-20}}}),
        );
        assert_eq!(send["disable_notification"], true);
        assert_eq!(send["reply_parameters"]["message_id"], 49);
        assert_eq!(send["message_thread_id"], 19);
        assert_eq!(
            send["reply_markup"]["inline_keyboard"][0][0]["callback_data"],
            value
        );
        let answer = body("answerCallbackQuery", ok.clone());
        assert_eq!(answer["callback_query_id"], "query");
        let edit = body("editMessageText", ok.clone());
        assert_eq!(edit["chat_id"], -20);
        assert_eq!(edit["message_id"], 50);
        assert_eq!(edit["reply_markup"]["inline_keyboard"], json!([]));
        assert_eq!(
            body("deleteMessage", ok),
            json!({"chat_id":-20,"message_id":50})
        );
    });
    let items = api.poll(0).unwrap();
    assert!(
        matches!(&items[0].event,Some(Event::Message{album:Some(album),photo:true,..}) if album=="album")
    );
    let Some(Event::Control(c)) = &items[1].event else {
        panic!()
    };
    assert!(matches!(c.action, Action::Hold) && c.chat == chat && c.actor == 7 && c.message == 50);
    let card = Card {
        link: None,
        reply_to: Some(49),
        text: "Collecting".into(),
        buttons: vec![vec![("Hold".into(), format!("z1:{ticket}:hold"))]],
    };
    assert_eq!(api.card(chat, None, &card).ok(), Some(50));
    api.answer_button("query", "Paused").unwrap();
    assert!(api
        .card(
            chat,
            Some(50),
            &Card {
                link: None,
                reply_to: None,
                text: "Done".into(),
                buttons: vec![]
            }
        )
        .is_ok());
    api.delete_card(chat, 50).unwrap();
    server.join().unwrap();
}

#[test]
fn only_direct_collect_commands_are_controls() {
    for verb in ["/collect", "/collect@test_bot", "/send", "/cancel"] {
        let mut u = json!({"message":{"chat":{"type":"group","id":-9},"message_id":21,"date":100,"from":{"id":7,"is_bot":false},"text":verb}});
        assert!(matches!(decode(&u), Some(Event::Control(_))));
        u["message"]["forward_origin"] = json!({"type":"hidden_user"});
        assert!(decode(&u).is_none());
    }
}

#[test]
fn album_is_one_multipart_with_one_heading_in_the_right_topic() {
    for reject_photo in [false, true] {
        let (listener, api) = loopback();
        let link = crate::session_link::SessionLink::new(
            "22222222-2222-4333-8444-555555555555",
            "11111111-2222-4333-8444-555555555555",
            "conversation",
            None,
        )
        .unwrap();
        let expected = link.url();
        let label = visit_label();
        let server = std::thread::spawn(move || {
            let reply = json!({"ok":true,"result":[
                {"message_id":12,"media_group_id":"x","chat":{"id":-5},"message_thread_id":22},
                {"message_id":13,"media_group_id":"x","chat":{"id":-5},"message_thread_id":22}
            ]});
            let route = "POST /bot1:fixture/sendMediaGroup";
            if reject_photo {
                exchange(&listener, route, 400, br#"{"ok":false,"error_code":400}"#);
            }
            let body = exchange(&listener, route, 200, reply.to_string().as_bytes());
            let text = String::from_utf8_lossy(&body);
            assert!(text.contains("name=\"message_thread_id\"\r\n\r\n22\r\n"));
            assert!(text.contains("name=\"chat_id\"\r\n\r\n-5\r\n"));
            let data = text
                .split_once("name=\"media\"\r\n\r\n")
                .unwrap()
                .1
                .lines()
                .next()
                .unwrap();
            let media: Value = serde_json::from_str(data).unwrap();
            assert_eq!(
                media[0]["caption"],
                format!("👤 You via Zerus\nPhotos\n\n{label}")
            );
            assert_eq!(
                media[0]["caption_entities"],
                json!([
                    {"type":"bold","offset":3,"length":13},
                    {"type":"text_link","offset":17,"length":6,"url":"https://example.test/photos"},
                    {"type":"text_link","offset":25,"length":label.encode_utf16().count(),"url":expected}
                ])
            );
            assert!(media[1]["caption"].is_null());
            for i in [0, 1] {
                assert_eq!(
                    media[i]["type"],
                    if reject_photo { "document" } else { "photo" }
                );
                assert_eq!(media[i]["media"], format!("attach://item{i}"));
                assert!(text.contains(&format!("name=\"item{i}\"; filename=\"screen{i}.png\"")));
            }
        });
        let files = [0, 1].map(|i| Attachment {
            name: format!("screen{i}.png"),
            mime: "image/png".into(),
            bytes: vec![0, 255, i].into(),
            reference: String::new(),
        });
        assert!(api
            .post_files(
                Address::Topic {
                    group: -5,
                    thread: 22
                },
                &files,
                Part {
                    link: Some(&link),
                    text: "👤 You via Zerus\n[Photos](https://example.test/photos)",
                    heading: true,
                    update: false
                }
            )
            .is_ok());
        server.join().unwrap();
    }
}

#[test]
fn link_retries_keep_media_and_only_drop_formatting_after_a_second_refusal() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let ok = br#"{"ok":true,"result":{"message_id":12,"chat":{"id":-5}}}"#;
        let album = br#"{"ok":true,"result":[{"message_id":12,"media_group_id":"x","chat":{"id":-5}},{"message_id":13,"media_group_id":"x","chat":{"id":-5}}]}"#;
        for method in ["sendMediaGroup", "sendPhoto", "sendDocument"] {
            let route = format!("POST /bot1:fixture/{method}");
            for attempt in 1..=3 {
                let body = if attempt == 1 {
                    exchange(&listener, &route, 400, br#"{"ok":false,"error_code":400,"description":"Bad Request: failed to send message #1 with the error message \"Entity URL 'https://bad.example.test/' is invalid: Wrong HTTP URL\""}"#)
                } else if attempt == 2 {
                    exchange(&listener, &route, 400, br#"{"ok":false,"error_code":400,"description":"Bad Request: can't parse entities"}"#)
                } else {
                    exchange(
                        &listener,
                        &route,
                        200,
                        if method == "sendMediaGroup" {
                            album
                        } else {
                            ok
                        },
                    )
                };
                let form = String::from_utf8_lossy(&body);
                assert_eq!(form.contains("caption_entities"), attempt < 3);
                assert_eq!(form.contains("\"type\":\"bold\""), attempt < 3);
                if attempt == 3 {
                    assert!(form.contains("Report bad good (https://good.example.test/)"));
                    assert!(!form.contains("parse_mode"));
                }
                assert!(form.contains("Report bad good"));
                assert_eq!(form.contains("https://bad.example.test/"), attempt == 1);
                assert!(form.contains("https://good.example.test/"));
                assert!(form.contains("name=\"chat_id\"\r\n\r\n-5\r\n"));
                if method == "sendMediaGroup" {
                    assert_eq!(form.matches("\"type\":\"photo\"").count(), 2);
                    assert_eq!(form.matches("Report").count(), 1);
                }
            }
        }
    });
    let mut files = [0, 1].map(|i| Attachment {
        name: format!("{i}.png"),
        mime: "image/png".into(),
        bytes: vec![i].into(),
        reference: String::new(),
    });
    for count in [2, 1, 1] {
        assert!(api
            .post_files(
                Address::Group(-5),
                &files[..count],
                "**Report** [bad](https://bad.example.test/) [good](https://good.example.test/)"
                    .into()
            )
            .is_ok());
        if count == 1 {
            files[0].mime = "application/octet-stream".into();
        }
    }
    server.join().unwrap();
}

#[test]
fn incomplete_album_receipt_never_triggers_fallback() {
    let (listener, api) = loopback();
    let server =
        std::thread::spawn(move || {
            exchange(&listener,"POST /bot1:fixture/sendMediaGroup",200,
        br#"{"ok":true,"result":[{"chat":{"id":-5},"message_id":12,"media_group_id":"x"}]}"#)
        });
    let files = [0, 1].map(|i| Attachment {
        name: format!("{i}.png"),
        mime: "image/png".into(),
        bytes: vec![i].into(),
        reference: String::new(),
    });
    assert!(matches!(
        api.post_files(Address::Group(-5), &files, "".into()),
        Err(PostFailure::Unknown(_))
    ));
    server.join().unwrap();
}

#[test]
fn existing_branding_is_preserved_and_sync_uses_only_the_chosen_bundled_photo() {
    use super::super::profile::{Avatar, Step};
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let photos = exchange(
            &listener,
            "POST /bot1:fixture/getUserProfilePhotos",
            200,
            br#"{"ok":true,"result":{"total_count":1,"photos":[[]]}}"#,
        );
        assert_eq!(
            serde_json::from_slice::<Value>(&photos).unwrap()["user_id"],
            1
        );
        for lang in ["", "ru"] {
            for method in [
                "setMyShortDescription",
                "setMyDescription",
                "setMyCommands",
                "setMyCommands",
            ] {
                let body = exchange(
                    &listener,
                    &format!("POST /bot1:fixture/{method}"),
                    200,
                    br#"{"ok":true,"result":true}"#,
                );
                let body: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(body["language_code"], lang);
                assert!(body.get("name").is_none());
            }
        }
        let photo = exchange(
            &listener,
            "POST /bot1:fixture/setMyProfilePhoto",
            200,
            br#"{"ok":true,"result":true}"#,
        );
        let text = String::from_utf8_lossy(&photo);
        assert!(
            text.contains("name=\"photo\"")
                && text.contains("attach://avatar")
                && text.contains("\"static\"")
        );
        assert!(text.contains("name=\"avatar\"; filename=\"zerus.jpg\""));
        let selected = include_bytes!("avatars/ambush.jpg");
        assert!(photo.windows(selected.len()).any(|part| part == selected));
    });
    let selected = Avatar::Ambush;
    assert_eq!(
        api.profile_step(Step::Inspect(0), selected),
        Ok(Step::Preserve)
    );
    let mut step = Step::Apply(0);
    for _ in 0..9 {
        step = api.profile_step(step, selected).unwrap();
    }
    assert_eq!(step, Step::Synced);
    server.join().unwrap();
}

#[test]
fn upgrade_requires_every_profile_field_to_be_empty_before_writing() {
    use super::super::profile::{Avatar, Step};
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        exchange(
            &listener,
            "POST /bot1:fixture/getUserProfilePhotos",
            200,
            br#"{"ok":true,"result":{"total_count":0,"photos":[]}}"#,
        );
        for lang in ["", "ru"] {
            for (method, value) in [
                ("getMyShortDescription", json!({"short_description":""})),
                ("getMyDescription", json!({"description":""})),
                ("getMyCommands", json!([])),
                ("getMyCommands", json!([])),
            ] {
                let body = exchange(
                    &listener,
                    &format!("POST /bot1:fixture/{method}"),
                    200,
                    json!({"ok":true,"result":value}).to_string().as_bytes(),
                );
                assert_eq!(
                    serde_json::from_slice::<Value>(&body).unwrap()["language_code"],
                    lang
                );
            }
        }
        for lang in ["", "ru"] {
            let body = exchange(
                &listener,
                "POST /bot1:fixture/getMyCommands",
                200,
                br#"{"ok":true,"result":[]}"#,
            );
            let request: Value = serde_json::from_slice(&body).unwrap();
            assert_eq!(request["language_code"], lang);
            assert_eq!(request["scope"]["type"], "default");
        }
        exchange(
            &listener,
            "POST /bot1:fixture/getMyShortDescription",
            200,
            br#"{"ok":true,"result":{"short_description":"Personal"}}"#,
        );
        exchange(
            &listener,
            "POST /bot1:fixture/getMyDescription",
            200,
            br#"{"ok":true,"result":{}}"#,
        );
    });
    let mut step = Step::Inspect(0);
    for _ in 0..11 {
        step = api.profile_step(step, Avatar::Mark).unwrap();
    }
    assert_eq!(step, Step::Apply(0));
    assert_eq!(
        api.profile_step(Step::Inspect(1), Avatar::Mark),
        Ok(Step::Preserve)
    );
    assert_eq!(
        api.profile_step(Step::Inspect(2), Avatar::Mark),
        Err(UNAVAILABLE)
    );
    server.join().unwrap();
}

#[test]
fn owner_private_topic_round_trip_and_group_notifications_on_the_wire() {
    let (listener, api) = loopback();
    let link = crate::session_link::SessionLink::new(
        "22222222-2222-4333-8444-555555555555",
        "11111111-2222-4333-8444-555555555555",
        "conversation",
        None,
    )
    .unwrap();
    let expected = link.url();
    let server = std::thread::spawn(move || {
        let body = |method: &str, status, response: Value| -> Value {
            let request = exchange(
                &listener,
                &format!("POST /bot1:fixture/{method}"),
                status,
                response.to_string().as_bytes(),
            );
            serde_json::from_slice(&request).unwrap()
        };
        let ok = |result: Value| json!({"ok":true,"result":result});
        body("getMe", 200, ok(json!({"id":1,"has_topics_enabled":true})));
        let create = body("createForumTopic", 200, ok(json!({"message_thread_id":42})));
        assert_eq!(create, json!({"chat_id":7,"name":"Design: Review"}));
        for rich in [true, false] {
            let request = if rich {
                body("sendRichMessageDraft", 200, ok(json!(true)))
            } else {
                body(
                    "sendRichMessageDraft",
                    400,
                    json!({"ok":false,"error_code":400}),
                );
                body("sendMessageDraft", 200, ok(json!(true)))
            };
            assert_eq!(request["chat_id"], 7);
            assert_eq!(request["message_thread_id"], 42);
            assert_eq!(request["draft_id"], 11);
            if rich {
                let draft = request["rich_message"]["markdown"].as_str().unwrap();
                assert!(draft.ends_with(&format!("]({expected})")));
                assert!(draft.encode_utf16().count() <= 4096);
            } else {
                assert_eq!(request["entities"][0]["url"], expected);
                assert!(request["text"].as_str().unwrap().encode_utf16().count() <= 4096);
            }
            assert!(request["can_stop"].is_null());
        }
        let final_reply = body(
            "sendRichMessage",
            200,
            ok(json!({"chat":{"id":7},"message_thread_id":42,"message_id":51})),
        );
        assert_eq!(final_reply["message_thread_id"], 42);
        assert!(final_reply["disable_notification"].is_null());
        for silent in [true, true, false] {
            let post = body(
                "sendMessage",
                200,
                ok(json!({"chat":{"id":-5},"message_thread_id":19,"message_id":52})),
            );
            assert_eq!(post["disable_notification"] == true, silent);
        }
    });
    let chat = Address::Private {
        owner: 7,
        thread: 42,
    };
    api.check_forum(7).unwrap();
    assert_eq!(api.create_topic(7, "Design: Review").unwrap(), 42);
    for text in ["🚀".repeat(2200), "Second".repeat(700)] {
        assert!(api.draft(chat, 11, &text, Some(&link)).is_ok());
    }
    assert!(api.post(chat, "**Done**".into()).is_ok());
    let group = Address::Topic {
        group: -5,
        thread: 19,
    };
    assert!(api.draft(group, 11, "Never in group", None).is_err());
    for heading in [true, false] {
        assert!(api
            .post(
                group,
                Part {
                    link: None,
                    text: "Step",
                    heading,
                    update: true
                }
            )
            .is_ok());
    }
    assert!(api.post(group, "Final".into()).is_ok());
    server.join().unwrap();
}

#[test]
fn only_specific_private_threads_can_carry_owner_input_and_buttons() {
    let mut update = json!({"message":{"message_id":9,"chat":{"type":"private","id":7},"from":{"id":7,"is_bot":false},"text":"hello"}});
    assert!(decode(&update).is_none());
    let chat = Address::Private {
        owner: 7,
        thread: 6,
    };
    update["message"]["message_thread_id"] = json!(6);
    update["message"]["is_topic_message"] = json!(true);
    assert!(matches!(decode(&update),Some(Event::Message{chat:c,..}) if c==chat));
    update["message"]["forward_origin"] = json!({"type":"hidden_user","sender_user_name":"Sam"});
    assert!(matches!(decode(&update),Some(Event::Message{chat:c,forward:Some(_),..}) if c==chat));
    update["message"]["from"]["id"] = json!(8);
    assert!(decode(&update).is_none());
    let mut cb = json!({"callback_query":{"id":"query","data":format!("z1:{}:send","a".repeat(32)),
        "from":{"id":7,"is_bot":false},"message":{"chat":{"type":"private","id":7},"message_id":8,
        "message_thread_id":6,"is_topic_message":true,"from":{"id":1,"is_bot":true}}}});
    assert!(matches!(decode(&cb),Some(Event::Control(c)) if c.chat==chat));
    cb["callback_query"]["from"]["id"] = json!(8);
    assert!(decode(&cb).is_none());
}

#[test]
fn private_topic_link_is_owner_scoped_and_disabled_mode_is_read_only() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        exchange(
            &listener,
            "POST /bot1:fixture/getMe",
            200,
            br#"{"ok":true,"result":{"id":1}}"#,
        );
    });
    assert!(matches!(
        api.check_forum(7),
        Err(crate::messaging::topics::TopicError::Stop(_))
    ));
    server.join().unwrap();
    let chat = Chat {
        id: Address::Private {
            owner: 7,
            thread: 52,
        },
        topic: Some(super::super::TopicTitle::new(Some("Design"), "Review")),
        scope: Scope::Session,
        title: "@fixture_bot".to_string(),
        message: 52,
        large: false,
    };
    assert_eq!(open(&chat), "https://t.me/fixture_bot/52");
}

#[test]
fn inline_progress_only_edits_verified_text_rich_and_media_prompts_then_sends_a_normal_final() {
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let request = |method: &str, id: i64, media: bool| -> Value {
            let mut receipt = json!({"chat":{"id":-5},"message_thread_id":19,"message_id":id});
            if media {
                receipt["caption"] = json!("👤 You\n📷");
                receipt["caption_entities"] = json!([{"type":"bold","offset":3,"length":3}]);
            }
            let bytes = exchange(
                &listener,
                &format!("POST /bot1:fixture/{method}"),
                200,
                json!({"ok":true,"result":receipt}).to_string().as_bytes(),
            );
            if method == "sendDocument" {
                assert!(String::from_utf8_lossy(&bytes).contains("👤 You\n📷"));
                Value::Null
            } else {
                serde_json::from_slice(&bytes).unwrap()
            }
        };
        for (send, id, field) in [
            ("sendMessage", 81, "text"),
            ("sendRichMessage", 82, "rich_message"),
            ("sendDocument", 83, "caption"),
        ] {
            let media = field == "caption";
            let original = request(send, id, media);
            let edit = if media {
                "editMessageCaption"
            } else {
                "editMessageText"
            };
            let first = request(edit, id, media);
            let second = request(edit, id, media);
            let restored = request(edit, id, media);
            for body in [&first, &second, &restored] {
                assert_eq!(body["message_id"], id);
                assert_eq!(body["chat_id"], -5);
                assert!(body.get("message_thread_id").is_none());
            }
            assert!(first[field].to_string().contains("First step"));
            assert!(second[field].to_string().contains("Second step"));
            assert!(!second[field].to_string().contains("First step"));
            if media {
                assert_eq!(restored[field], "👤 You\n📷");
                assert_eq!(
                    first["caption_entities"][1]["offset"],
                    "👤 You\n📷\n\n".encode_utf16().count()
                );
                assert_eq!(restored["caption_entities"].as_array().unwrap().len(), 1);
            } else {
                assert_eq!(restored[field], original[field]);
                assert_eq!(restored["entities"], original["entities"]);
            }
        }
        let final_reply = request("sendMessage", 84, false);
        assert_eq!(final_reply["text"], "All done");
        assert!(final_reply.get("disable_notification").is_none());
    });
    let group = Address::Topic {
        group: -5,
        thread: 19,
    };
    for (text, media) in [
        ("👤 You\nCheck it", false),
        ("👤 You\n**Check**", false),
        ("👤 You\n📷", true),
    ] {
        let part = Part {
            link: None,
            text,
            heading: true,
            update: false,
        };
        let target = if media {
            let file = Attachment {
                name: "report.txt".into(),
                mime: "text/plain".into(),
                bytes: vec![1, 2].into(),
                reference: String::new(),
            };
            api.post_files(group, &[file], part).ok().flatten().unwrap()
        } else {
            api.post_prompt(group, part).ok().unwrap().1.unwrap()
        };
        for preview in [
            Some("💭 Progress\nFirst step"),
            Some("💭 Progress\nSecond step"),
            None,
        ] {
            assert!(api.edit_prompt(&target, preview).is_ok());
        }
    }
    assert!(api.post(group, "All done".into()).is_ok());
    server.join().unwrap();
}

#[test]
fn links_survive_plain_rich_silent_and_edited_messages_and_card_controls() {
    let (listener, api) = loopback();
    let link = crate::session_link::SessionLink::new(
        "22222222-2222-4333-8444-555555555555",
        "11111111-2222-4333-8444-555555555555",
        "conversation",
        Some(("run", 42)),
    )
    .unwrap();
    let expected = link.url();
    let server = std::thread::spawn(move || {
        let ok = br#"{"ok":true,"result":{"message_id":12,"chat":{"id":-5}}}"#;
        for (i, method) in [
            "sendMessage",
            "editMessageText",
            "sendRichMessage",
            "sendMessage",
            "sendMessage",
            "sendDocument",
        ]
        .into_iter()
        .enumerate()
        {
            let bytes = exchange(&listener, &format!("POST /bot1:fixture/{method}"), 200, ok);
            if i == 5 {
                let text = String::from_utf8_lossy(&bytes);
                assert!(text.contains("name=\"reply_markup\""));
                assert!(text.contains(&expected));
                continue;
            }
            let request: Value = serde_json::from_slice(&bytes).unwrap();
            let rows = request["reply_markup"]["inline_keyboard"]
                .as_array()
                .unwrap();
            assert_eq!(rows.last().unwrap()[0]["url"], expected);
            if i == 4 {
                assert_eq!(rows[0][0]["callback_data"], "cancel");
            }
            if i == 3 {
                assert_eq!(request["disable_notification"], true);
            }
            if i == 2 {
                assert!(request["disable_notification"].is_null());
            }
        }
    });
    let chat = Address::Group(-5);
    let part = Part {
        text: "👤 You via Zerus\nHi",
        link: Some(&link),
        update: false,
        heading: true,
    };
    let (_, prompt) = api.post_prompt(chat, part).unwrap();
    api.edit_prompt(&prompt.unwrap(), Some("progress")).unwrap();
    api.post(
        chat,
        Part {
            text: "**reply**",
            heading: false,
            ..part
        },
    )
    .unwrap();
    api.post(
        chat,
        Part {
            text: "status",
            update: true,
            ..part
        },
    )
    .unwrap();
    api.card(
        chat,
        None,
        &crate::messaging::collect::Card {
            link: Some(link.clone()),
            reply_to: Some(2),
            text: "Queued".into(),
            buttons: vec![vec![("Cancel".into(), "cancel".into())]],
        },
    )
    .unwrap();
    let file = Attachment {
        name: "file.txt".into(),
        mime: "text/plain".into(),
        bytes: vec![1, 2].into(),
        reference: String::new(),
    };
    api.post_files(chat, &[file], part).unwrap();
    server.join().unwrap();
}

#[test]
fn command_upgrade_extends_stock_menus_only_and_never_touches_branding() {
    use crate::messaging::profile::{Avatar, Step};
    let (listener, api) = loopback();
    let server = std::thread::spawn(move || {
        let stock = json!([
            {"command":"collect","description":"Collect several messages for one task"},
            {"command":"send","description":"Send the collected messages now"},
            {"command":"cancel","description":"Discard the collected messages"}
        ]);
        let request = |method: &str, result: Value| -> Value {
            let bytes = exchange(
                &listener,
                &format!("POST /bot1:fixture/{method}"),
                200,
                json!({"ok":true,"result":result}).to_string().as_bytes(),
            );
            serde_json::from_slice(&bytes).unwrap()
        };
        let custom = json!([{"command":"start","description":"My bot"}]);
        let first = request("getMyCommands", custom.clone());
        assert_eq!(first["scope"]["type"], "all_private_chats");
        let second = request("getMyCommands", stock.clone());
        assert_eq!(second["scope"]["type"], "all_group_chats");
        let write = request("setMyCommands", json!(true));
        assert_eq!(write["language_code"], "");
        assert_eq!(write["scope"], second["scope"]);
        assert_eq!(write["commands"][3]["command"], "progress");
        assert_eq!(write["commands"][0], stock[0]);
        for result in [json!([]), custom] {
            assert_eq!(request("getMyCommands", result)["language_code"], "ru");
        }
    });
    let mut step = Step::CheckMenu(0);
    for _ in 0..5 {
        step = api.profile_step(step, Avatar::Shadow).unwrap();
    }
    assert_eq!(step, Step::Synced);
    server.join().unwrap();
}
