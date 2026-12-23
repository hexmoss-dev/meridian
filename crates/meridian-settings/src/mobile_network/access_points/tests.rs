use super::*;

#[test]
fn saving_with_empty_apn_keeps_the_form_and_its_fields_open() {
    let mut open = Some(Open::Form(Form {
        editing: Some(1),
        name: "Carrier".to_owned(),
        apn: "   ".to_owned(),
        username: "user".to_owned(),
        password: Secret::from("secret"),
    }));
    assert!(take_ready_form(&mut open).is_none());
    assert!(
        matches!(
            &open,
            Some(Open::Form(kept))
                if kept.editing == Some(1)
                    && kept.name == "Carrier"
                    && kept.username == "user"
                    && kept.password.as_str() == "secret"
        ),
        "saving with an empty APN closed the form and discarded typed fields"
    );

    let mut closed = None;
    assert!(take_ready_form(&mut closed).is_none());
    assert!(closed.is_none(), "saving while closed opened the list");

    if let Some(Open::Form(form)) = &mut open {
        form.apn = "internet".to_owned();
    }
    let saved = take_ready_form(&mut open).expect("ready form saves");
    assert_eq!(saved.name, "Carrier");
    assert_eq!(saved.apn, "internet");
    assert!(matches!(open, Some(Open::List)));
}
