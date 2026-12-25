use kwebbol::group_events::{GroupChange, Person, group_line};

fn person(name: &str) -> Person {
    Person {
        jid: format!("{name}@s.whatsapp.net"),
        name: name.to_string(),
        me: false,
    }
}

fn me() -> Person {
    Person {
        me: true,
        ..person("me")
    }
}

fn line(actor: Option<&Person>, change: GroupChange) -> String {
    group_line(actor, &change).expect("the change has a line")
}

#[test]
fn joins_and_leaves_say_who_did_it() {
    let (anna, bob, carol) = (person("Anna"), person("Bob"), person("Carol"));
    let added = GroupChange::Added(vec![bob.clone(), carol.clone()]);
    assert_eq!(line(Some(&anna), added), "Anna added Bob and Carol");
    let joined = GroupChange::Added(vec![bob.clone()]);
    assert_eq!(line(Some(&bob), joined), "Bob joined");
    let removed = GroupChange::Removed(vec![bob.clone()]);
    assert_eq!(line(Some(&anna), removed.clone()), "Anna removed Bob");
    assert_eq!(line(Some(&bob), removed.clone()), "Bob left");
    assert_eq!(line(None, removed), "Bob left");
}

#[test]
fn you_are_named_first_and_read_as_you() {
    let (anna, bob) = (person("Anna"), person("Bob"));
    let added = GroupChange::Added(vec![bob.clone(), me()]);
    assert_eq!(line(Some(&anna), added), "Anna added you and Bob");
    let removed = GroupChange::Removed(vec![bob.clone()]);
    assert_eq!(line(Some(&me()), removed), "You removed Bob");
    let promoted = GroupChange::Promoted(vec![me()]);
    assert_eq!(line(None, promoted), "You are now an admin");
}

#[test]
fn admin_changes_read_for_one_and_for_more() {
    let (anna, bob, carol) = (person("Anna"), person("Bob"), person("Carol"));
    let both = vec![bob.clone(), carol.clone()];
    let promoted = GroupChange::Promoted(both.clone());
    assert_eq!(
        line(Some(&anna), promoted),
        "Anna made Bob and Carol admins"
    );
    let demoted = GroupChange::Demoted(vec![bob]);
    assert_eq!(
        line(Some(&anna), demoted.clone()),
        "Anna removed Bob as admin"
    );
    assert_eq!(line(None, demoted), "Bob is no longer an admin");
    let demoted = GroupChange::Demoted(both);
    assert_eq!(line(None, demoted), "Bob and Carol are no longer admins");
}

#[test]
fn a_new_name_and_description_are_shown() {
    let anna = person("Anna");
    let renamed = GroupChange::Renamed("Trip".to_string());
    assert_eq!(
        line(Some(&anna), renamed),
        "Anna changed the group name to “Trip”"
    );
    let described = GroupChange::Described(Some("Bring snacks\n\nand water".to_string()));
    assert_eq!(
        line(Some(&anna), described),
        "Anna changed the group description: Bring snacks and water"
    );
    let cleared = GroupChange::Described(None);
    assert_eq!(line(None, cleared), "The group description was removed");
    assert!(group_line(None, &GroupChange::Added(Vec::new())).is_none());
}
