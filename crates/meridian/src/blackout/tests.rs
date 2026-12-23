use super::is_prompt_program;

#[test]
fn a_prompt_is_known_by_its_whole_name_or_the_kernel_s_cut() {
    assert!(is_prompt_program("meridian-polkit-agent"));
    assert!(is_prompt_program("meridian-polkit"));
    assert!(!is_prompt_program("meridian-polki"));
    assert!(!is_prompt_program("meridian-shell"));
}
