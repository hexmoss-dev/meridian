use super::*;

const DATABASE: &str = r#"<?xml version="1.0" encoding='utf-8'?>
<!DOCTYPE serviceproviders SYSTEM "serviceproviders.2.dtd">
<serviceproviders format="2.0">
<country code="de">
  <provider>
<name>Home Mobile</name>
<gsm>
  <network-id mcc="262" mnc="01"/>
  <network-id mcc="262" mnc="06"/>
  <apn value="internet.home">
    <plan type="postpaid"/>
    <usage type="internet"/>
    <name>Contract</name>
    <username>home</username>
    <password>hm</password>
  </apn>
  <apn value="mms.home"><usage type="mms"/></apn>
  <apn value="plain.home"/>
</gsm>
  </provider>
  <provider>
<name>Lodger</name>
<gsm>
  <network-id mcc="262" mnc="01"/>
  <apn value="internet.lodger"><usage type="internet"/></apn>
</gsm>
  </provider>
  <provider>
<name>Elsewhere</name>
<gsm>
  <network-id mcc="262" mnc="02"/>
  <apn value="internet.elsewhere"><usage type="internet"/></apn>
</gsm>
<cdma><name>Old</name></cdma>
  </provider>
</country>
</serviceproviders>"#;

fn apns(code: &str, operator: &str) -> Vec<String> {
    access_points(DATABASE, code, operator)
        .into_iter()
        .map(|point| point.apn)
        .collect()
}

#[test]
fn a_network_s_access_points_for_the_internet_are_found_by_its_code() {
    assert_eq!(
        apns("26201", ""),
        ["internet.home", "plain.home", "internet.lodger"]
    );
    assert_eq!(apns("26206", ""), ["internet.home", "plain.home"]);
    assert_eq!(apns("26202", ""), ["internet.elsewhere"]);
    assert_eq!(apns("26203", ""), [""; 0]);
    assert_eq!(apns("26", ""), [""; 0]);
    assert_eq!(
        access_points(DATABASE, "26201", "")[0],
        AccessPoint {
            operator: "Home Mobile".to_owned(),
            name: "Contract".to_owned(),
            apn: "internet.home".to_owned(),
            username: "home".to_owned(),
            password: "hm".to_owned(),
        }
    );
}

#[test]
fn the_sim_s_own_operator_comes_before_those_sharing_its_network() {
    assert_eq!(
        apns("26201", "lodger "),
        ["internet.lodger", "internet.home", "plain.home"]
    );
}

#[test]
fn a_database_that_is_not_xml_gives_none() {
    assert_eq!(access_points("<serviceproviders", "26201", ""), []);
}
