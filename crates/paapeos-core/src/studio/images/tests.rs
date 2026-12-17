use super::*;
use serde_json::json;

fn declaration(slots: Slots) -> WorkflowDeclaration {
    WorkflowDeclaration {
        id: "portrait".into(),
        name: "Portrait".into(),
        service: None,
        file: "/etc/paapeos/portrait.json".into(),
        slots,
    }
}

fn document() -> Value {
    json!({
        "3": { "class_type": "KSampler", "inputs": { "seed": 1, "steps": 20 } },
        "4": { "class_type": "CheckpointLoaderSimple", "inputs": { "ckpt_name": "a.safetensors" } },
        "5": { "class_type": "EmptyLatentImage", "inputs": { "width": 512, "height": 512 } },
        "6": { "class_type": "CLIPTextEncode", "inputs": { "text": "" } },
        "7": { "class_type": "CLIPTextEncode", "inputs": { "text": "" } }
    })
}

fn full() -> Slots {
    Slots {
        prompt: "/6/inputs/text".into(),
        negative: Some("/7/inputs/text".into()),
        seed: Some("/3/inputs/seed".into()),
        width: Some("/5/inputs/width".into()),
        height: Some("/5/inputs/height".into()),
        steps: Some("/3/inputs/steps".into()),
        model: Some("/4/inputs/ckpt_name".into()),
    }
}

#[test]
fn a_workflow_is_checked_when_it_loads() {
    let text = document().to_string();
    assert!(Workflow::load(declaration(full()), &text).is_ok());
    let mut wrong = full();
    wrong.seed = Some("/99/inputs/seed".into());
    let error = Workflow::load(declaration(wrong), &text).unwrap_err();
    assert!(error.contains("slots.seed"), "{error}");
    assert!(Workflow::load(declaration(full()), "[1]").is_err());
    assert!(Workflow::load(declaration(full()), "not json").is_err());
}

#[test]
fn only_typed_parameters_are_written_at_their_pointers() {
    let workflow = Workflow::load(declaration(full()), &document().to_string()).unwrap();
    let models = vec!["b.safetensors".to_string()];
    let request = GenerateRequest {
        workflow: "portrait".into(),
        prompt: "a lighthouse at dusk".into(),
        negative: Some("blur".into()),
        seed: Some(42),
        width: Some(768),
        height: Some(1024),
        steps: Some(30),
        model: Some("b.safetensors".into()),
    };
    let filled = workflow.fill(&request, &models).unwrap();
    assert_eq!(filled["6"]["inputs"]["text"], "a lighthouse at dusk");
    assert_eq!(filled["7"]["inputs"]["text"], "blur");
    assert_eq!(filled["3"]["inputs"]["seed"], 42);
    assert_eq!(filled["5"]["inputs"]["width"], 768);
    assert_eq!(filled["4"]["inputs"]["ckpt_name"], "b.safetensors");
    // Everything else is the operator's document, unchanged.
    assert_eq!(filled["3"]["class_type"], "KSampler");

    let bad = |change: fn(&mut GenerateRequest)| {
        let mut request = request.clone();
        change(&mut request);
        workflow.fill(&request, &models).unwrap_err()
    };
    assert!(bad(|r| r.prompt = "  ".into()).contains("empty"));
    assert!(bad(|r| r.prompt = "x".repeat(PROMPT_MAX + 1)).contains("longer"));
    assert!(bad(|r| r.prompt = "a\u{1b}[2J".into()).contains("control"));
    assert!(bad(|r| r.width = Some(100)).contains("multiple of 8"));
    assert!(bad(|r| r.height = Some(8192)).contains("from 64 to 4096"));
    assert!(bad(|r| r.steps = Some(0)).contains("steps"));
    assert!(bad(|r| r.model = Some("../../etc/passwd".into())).contains("no model"));
}

#[test]
fn a_parameter_the_workflow_does_not_take_is_refused() {
    let slots = Slots {
        prompt: "/6/inputs/text".into(),
        ..Slots::default()
    };
    let workflow = Workflow::load(declaration(slots), &document().to_string()).unwrap();
    let request = GenerateRequest {
        workflow: "portrait".into(),
        prompt: "x".into(),
        seed: Some(1),
        ..GenerateRequest::default()
    };
    assert!(workflow
        .fill(&request, &[])
        .unwrap_err()
        .contains("no seed"));
    assert_eq!(workflow.declaration.slots.names(), vec!["prompt"]);
}

#[test]
fn settings_are_checked() {
    let mut settings = ImagesSettings {
        workflows: vec![declaration(full())],
    };
    assert!(settings.validate().is_ok());
    settings.workflows.push(declaration(full()));
    assert!(settings.validate().unwrap_err().contains("twice"));
    settings.workflows.pop();
    settings.workflows[0].slots.prompt = "6.text".into();
    assert!(settings.validate().unwrap_err().contains("JSON pointer"));
}
