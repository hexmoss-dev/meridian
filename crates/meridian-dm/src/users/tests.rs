use super::*;

const PASSWD: &str = "\
root:x:0:0:Super User:/root:/bin/bash
# a comment
ada:x:1000:1000:Ada Lovelace,,,:/home/ada:/bin/zsh
nobody:x:65534:65534:Kernel Overflow User:/:/usr/sbin/nologin
backup:x:1001:1001::/home/backup:/usr/bin/false
grace:x:1002:1002::/home/grace:/bin/bash
broken:x:1003
";

#[test]
fn people_are_those_in_the_range_with_a_shell() {
    let people = people(PASSWD, "", |name| {
        (name == "ada").then(|| "/var/lib/AccountsService/icons/ada".to_owned())
    });
    assert_eq!(
        people,
        [
            User {
                name: "ada".to_owned(),
                real_name: Some("Ada Lovelace".to_owned()),
                icon: Some("/var/lib/AccountsService/icons/ada".to_owned()),
                last_session: None,
            },
            User {
                name: "grace".to_owned(),
                real_name: None,
                icon: None,
                last_session: None,
            },
        ]
    );
}

#[test]
fn login_defs_can_move_the_range() {
    let defs = "# ids\nUID_MIN\t\t 500\nUID_MAX 1001\nGID_MIN 500\n";
    assert_eq!(people_ids(defs), (500, 1001));
    let names: Vec<String> = people(PASSWD, defs, |_| None)
        .into_iter()
        .map(|user| user.name)
        .collect();
    assert_eq!(names, ["ada"]);
}

#[test]
fn an_account_keeps_its_ids_home_and_shell() {
    let ada = &accounts(PASSWD)[1];
    assert_eq!(
        (ada.uid, ada.gid, ada.home.as_str(), ada.shell.as_str()),
        (1000, 1000, "/home/ada", "/bin/zsh")
    );
}
