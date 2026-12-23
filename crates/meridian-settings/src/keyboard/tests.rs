use super::*;

#[test]
fn layouts_and_their_variants_are_known_by_their_ids() {
    let registry = r#"<?xml version="1.0" encoding="UTF-8"?>
            <!DOCTYPE xkbConfigRegistry SYSTEM "xkb.dtd">
            <xkbConfigRegistry version="1.1">
              <modelList><model><configItem><name>pc105</name>
                <description>Generic 105-key PC</description></configItem></model></modelList>
              <layoutList>
                <layout>
                  <configItem><name>gr</name><shortDescription>el</shortDescription>
                    <description>Greek</description>
                    <languageList><iso639Id>gre</iso639Id></languageList></configItem>
                  <variantList>
                    <variant><configItem><name>simple</name>
                      <description>Greek (simple)</description></configItem></variant>
                  </variantList>
                </layout>
                <layout>
                  <configItem><name>us</name><description>English (US) &amp; more</description></configItem>
                </layout>
              </layoutList>
            </xkbConfigRegistry>"#;
    let layouts = parse_layouts(quick_xml::de::from_str(registry).unwrap());
    assert_eq!(layouts["gr"], "Greek");
    assert_eq!(layouts["gr+simple"], "Greek (simple)");
    assert_eq!(layouts["us"], "English (US) & more");
    assert_eq!(layouts.len(), 3);
}
