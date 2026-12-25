use super::stand_in::StandIn;
use super::*;

fn console(name: &str, slot: &str, input: &str) -> DeclaredConsole {
    DeclaredConsole {
        name: name.into(),
        slot: slot.into(),
        input: input.into(),
    }
}

fn options(socket_port: Option<u16>) -> GbsControlOptions {
    GbsControlOptions {
        consoles: vec![
            console("Console", "B", "HDMI 2"),
            console("Handheld", ":", "HDMI 2"),
        ],
        socket_port,
    }
}

fn converter(device: &StandIn) -> GbsControl {
    GbsControl::new(
        &format!("http://127.0.0.1:{}", device.port),
        "Converter",
        options(Some(device.socket)),
    )
    .unwrap()
}

fn on(state: &ConverterState) -> Vec<&str> {
    let filters = state.filters.iter().filter(|one| one.on);
    filters.map(|one| one.id.as_str()).collect()
}

#[test]
fn a_state_is_read_as_the_firmware_writes_it() {
    // Scan lines and peaking in the first byte, step response in the second.
    let state = parse_state("#9BJP@").unwrap();
    assert_eq!(state.slot.as_deref(), Some("B"));
    assert_eq!(state.resolution.as_deref(), Some("custom"));
    assert!(state.scanlines);
    assert_eq!(on(&state), ["peaking", "step_response"]);
    // The options this adapter does not show change nothing of it.
    let state = parse_state("#0;qoG").unwrap();
    assert_eq!((state.slot, state.resolution), (None, None));
    for (code, name) in [('1', "960p"), ('5', "1080p"), ('8', "passthrough")] {
        let state = parse_state(&format!("#{code}A@@@")).unwrap();
        assert_eq!(state.resolution.as_deref(), Some(name));
    }
    // Lines of the log.
    for text in ["", "#", "# log\r\n", "# log ", "scanlines: ", "@5A@@@"] {
        assert!(parse_state(text).is_none(), "{text:?}");
    }
    assert_eq!(SLOTS.len(), 72);
}

#[test]
fn only_a_private_address_is_accepted() {
    let build = |url: &str| GbsControl::new(url, "Converter", options(None)).map(|_| ());
    for url in [
        "http://127.0.0.1",
        "http://10.1.2.3/",
        "http://172.16.0.9:8080",
        "http://192.168.77.9",
        "http://169.254.7.7",
        "http://[::1]",
        "http://[fd00::9]",
        "http://[fe80::9]",
        "http://localhost",
    ] {
        assert_eq!(build(url), Ok(()), "{url}");
    }
    for url in [
        "http://9.9.9.9",
        "http://100.64.0.9",
        "http://172.32.0.9",
        "http://192.0.2.9",
        "http://0.0.0.0",
        "http://[2001:db8::9]",
        "http://[::ffff:9.9.9.9]",
    ] {
        let error = build(url).unwrap_err();
        assert!(error.contains("private address"), "{url}: {error}");
    }
    for url in [
        "https://127.0.0.1",
        "http://ana:secret@127.0.0.1",
        "http://127.0.0.1/page",
        "http://127.0.0.1/?x",
    ] {
        assert!(build(url).is_err(), "{url}");
    }
}

#[test]
fn a_name_is_refused_when_one_of_its_addresses_is_not_private() {
    let all = |texts: &[&str]| -> Vec<IpAddr> {
        texts.iter().map(|text| text.parse().unwrap()).collect()
    };
    let name = "converter.example.org";
    assert!(private_only(name, &all(&["192.168.77.9", "9.9.9.9"])).is_err());
    assert!(private_only(name, &[]).is_err());
    assert_eq!(
        private_only(name, &all(&["fd00::9", "192.168.77.9"])),
        Ok("192.168.77.9".parse().unwrap())
    );
}

#[test]
fn consoles_are_checked_when_it_is_built() {
    let build = |consoles| {
        let options = GbsControlOptions {
            consoles,
            socket_port: None,
        };
        GbsControl::new("http://127.0.0.1", "Converter", options)
    };
    let built = build(vec![console("Console", "B", "HDMI 2")]).unwrap();
    assert_eq!(built.consoles()[0].id, "console-1");
    assert_eq!(built.socket_port, SOCKET_PORT);
    for wrong in [
        vec![],
        vec![console("Console", "", "HDMI 2")],
        vec![console("Console", "AB", "HDMI 2")],
        vec![console("Console", "&", "HDMI 2")],
        vec![console(" ", "B", "HDMI 2")],
        vec![console("Console", "B", "")],
    ] {
        assert!(build(wrong.clone()).is_err(), "{wrong:?}");
    }
}

#[tokio::test]
async fn choosing_a_console_sends_its_slot_and_loads_it() {
    let device = StandIn::start().await;
    let converter = converter(&device);
    let before = converter.state().await.unwrap();
    assert_eq!(before.slot.as_deref(), Some("A"));
    assert_eq!(before.resolution.as_deref(), Some("1080p"));
    assert_eq!(on(&before), ["line_filter"]);
    assert!(device.asked().is_empty());

    for slot in ["B", ":"] {
        converter
            .apply(&ConverterCommand::Slot(slot.into()))
            .await
            .unwrap();
        assert_eq!(device.asked(), [&format!("/slot/set?slot={slot}"), LOAD]);
        let state = converter.state().await.unwrap();
        assert_eq!(state.slot.as_deref(), Some(slot));
        assert_eq!(state.resolution.as_deref(), Some("custom"));
    }
    // A slot no console declares never reaches it.
    let error = converter
        .apply(&ConverterCommand::Slot("C".into()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("no console"), "{error}");
    assert!(device.asked().is_empty());
}

#[tokio::test]
async fn a_setting_changes_once_and_only_when_it_differs() {
    let device = StandIn::start().await;
    let converter = converter(&device);
    for (command, asked) in [
        (ConverterCommand::Scanlines(true), vec!["/uc?7"]),
        (ConverterCommand::Scanlines(true), vec![]),
        (
            ConverterCommand::Filter("line_filter".into(), false),
            vec!["/uc?m"],
        ),
        (
            ConverterCommand::Filter("peaking".into(), true),
            vec!["/sc?f"],
        ),
        (
            ConverterCommand::Filter("step_response".into(), true),
            vec!["/sc?V"],
        ),
        (ConverterCommand::Resolution("720p".into()), vec!["/uc?g"]),
        (ConverterCommand::Resolution("720p".into()), vec![]),
    ] {
        converter.apply(&command).await.unwrap();
        assert_eq!(device.asked(), asked, "{command:?}");
    }
    let state = converter.state().await.unwrap();
    assert!(state.scanlines);
    assert_eq!(on(&state), ["peaking", "step_response"]);
    assert_eq!(state.resolution.as_deref(), Some("720p"));
    for unknown in [
        ConverterCommand::Filter("a".into(), true),
        ConverterCommand::Resolution("custom".into()),
    ] {
        assert!(converter.apply(&unknown).await.is_err());
        assert!(device.asked().is_empty(), "{unknown:?}");
    }
}

#[tokio::test]
async fn restoring_takes_the_filters_saved_and_loads_the_slot() {
    let device = StandIn::start().await;
    let converter = converter(&device);
    converter.apply(&ConverterCommand::Restore).await.unwrap();
    assert_eq!(device.asked(), ["/gbs/restore-filters", LOAD]);
    let state = converter.state().await.unwrap();
    assert!(state.scanlines);
    assert_eq!(on(&state), ["peaking", "step_response"]);
    assert_eq!(state.resolution.as_deref(), Some("custom"));
}

#[tokio::test]
async fn a_change_cut_half_way_is_put_back() {
    let device = StandIn::start().await;
    let converter = converter(&device);
    let kept = converter.state().await.unwrap();
    device.device.lock().unwrap().fails = Some((LOAD, 1));
    let error = converter
        .apply(&ConverterCommand::Slot("B".into()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("HTTP 500"), "{error}");
    assert_ne!(converter.state().await.unwrap(), kept);
    device.asked();
    converter.put_back(&kept).await.unwrap();
    assert_eq!(converter.state().await.unwrap(), kept);
    // The slot chose its own profile, so the resolution is chosen again.
    assert_eq!(device.asked(), ["/slot/set?slot=A", "/uc?s"]);
    // Nothing differs now, so nothing is sent.
    converter.put_back(&kept).await.unwrap();
    assert!(device.asked().is_empty());

    // From a slot's own profile and other filters, all of it comes back.
    {
        let mut device = device.device.lock().unwrap();
        (device.slot, device.output) = ('Z', '9');
    }
    let kept = converter.state().await.unwrap();
    converter
        .apply(&ConverterCommand::Slot("B".into()))
        .await
        .unwrap();
    converter.apply(&ConverterCommand::Restore).await.unwrap();
    converter.put_back(&kept).await.unwrap();
    assert_eq!(converter.state().await.unwrap(), kept);
}

#[tokio::test]
async fn without_a_picture_the_slot_is_chosen_and_the_resolution_refused() {
    let device = StandIn::start().await;
    device.device.lock().unwrap().output = '0';
    let converter = converter(&device);
    let error = converter
        .apply(&ConverterCommand::Resolution("720p".into()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("no picture"), "{error}");
    assert!(device.asked().is_empty());
    converter
        .apply(&ConverterCommand::Slot("B".into()))
        .await
        .unwrap();
    let state = converter.state().await.unwrap();
    assert_eq!((state.slot.as_deref(), state.resolution), (Some("B"), None));
}

#[tokio::test]
async fn a_redirect_is_never_followed() {
    let device = StandIn::start().await;
    device.device.lock().unwrap().redirects = true;
    let converter = converter(&device);
    let error = converter
        .apply(&ConverterCommand::Slot("B".into()))
        .await
        .unwrap_err();
    assert!(error.to_string().contains("redirect"), "{error}");
    assert_eq!(device.asked(), ["/slot/set?slot=B"]);
}

#[tokio::test]
async fn one_that_does_not_answer_says_so_in_words() {
    // Nothing listens on a port just freed.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .and_then(|listener| listener.local_addr())
        .unwrap()
        .port();
    let converter = GbsControl::new(
        &format!("http://127.0.0.1:{port}"),
        "Converter",
        options(Some(port)),
    )
    .unwrap();
    let error = converter.state().await.unwrap_err().to_string();
    assert!(error.contains("gbs-control"), "{error}");
}
