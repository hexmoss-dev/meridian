use super::*;

#[test]
fn the_answer_gives_the_colour_and_each_notation_in_order() {
    let answer = r##"{"ok":true,"color":"#3584e4","formats":{"cmyk":"cmyk(77%, 42%, 0%, 11%)","hex":"#3584e4","hsl":"hsl(213, 76%, 55%)","hsv":"hsv(213, 77%, 89%)","oklch":"oklch(61.4% 0.164 255.3)","rgb":"rgb(53, 132, 228)"}}"##;
    let picked = picked_of(answer).unwrap().unwrap();
    assert_eq!(Some(picked.color), color::parse("#3584e4"));
    assert_eq!(
        picked.written,
        [
            "#3584e4",
            "rgb(53, 132, 228)",
            "hsl(213, 76%, 55%)",
            "hsv(213, 77%, 89%)",
            "oklch(61.4% 0.164 255.3)",
            "cmyk(77%, 42%, 0%, 11%)"
        ]
    );
    assert!(
        picked_of(r#"{"ok":false,"error":"given up"}"#)
            .unwrap()
            .is_none()
    );
    assert!(picked_of(r##"{"ok":true,"color":"#3584e4"}"##).is_err());
}
