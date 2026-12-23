use zeroize::Zeroizing;

use super::*;

#[derive(Default)]
struct Answering {
    prompts: usize,
    gives_up: Option<usize>,
    panics: Option<usize>,
}

impl Conversation for Answering {
    fn ask(&mut self, _text: &str, secret: bool) -> Option<Zeroizing<String>> {
        let prompt = self.prompts;
        self.prompts += 1;
        assert!(self.panics != Some(prompt), "prompt {prompt}");
        (self.gives_up != Some(prompt))
            .then(|| Zeroizing::new(if secret { "secret" } else { "ada" }.to_owned()))
    }

    fn tell(&mut self, _text: &str, _error: bool) {}
}

fn message(style: c_int, text: &CStr) -> pam_message {
    pam_message {
        msg_style: style,
        msg: text.as_ptr(),
    }
}

fn conversed(
    messages: &[*const pam_message],
    answering: Answering,
) -> (c_int, Vec<Option<String>>) {
    let mut conversation: Box<dyn Conversation> = Box::new(answering);
    let mut responses: *mut pam_response = ptr::null_mut();
    let count = c_int::try_from(messages.len()).expect("a few messages");
    // SAFETY: as PAM would pass them.
    let code = unsafe {
        converse(
            count,
            messages.as_ptr(),
            &raw mut responses,
            (&raw mut conversation).cast(),
        )
    };
    let mut answers = Vec::new();
    if !responses.is_null() {
        for index in 0..messages.len() {
            // SAFETY: one answer for each message, strings from strdup.
            unsafe {
                let answer = (*responses.add(index)).resp;
                answers.push(
                    (!answer.is_null())
                        .then(|| CStr::from_ptr(answer).to_string_lossy().into_owned()),
                );
                libc::free(answer.cast());
            }
        }
        // SAFETY: from calloc.
        unsafe { libc::free(responses.cast()) };
    }
    (code, answers)
}

#[test]
fn each_prompt_is_answered_and_the_rest_told() {
    let (password, info, login) = (c"Password: ", c"Hello", c"Login: ");
    let messages = [
        message(PAM_PROMPT_ECHO_OFF, password),
        message(PAM_TEXT_INFO, info),
        message(PAM_PROMPT_ECHO_ON, login),
    ];
    let pointers: Vec<_> = messages.iter().map(ptr::from_ref).collect();
    let (code, answers) = conversed(&pointers, Answering::default());
    assert_eq!(code, PAM_SUCCESS);
    assert_eq!(
        answers,
        [Some("secret".to_owned()), None, Some("ada".to_owned())]
    );
}

#[test]
fn missing_messages_or_a_conversation_given_up_answer_nothing() {
    let password = message(PAM_PROMPT_ECHO_OFF, c"Password: ");
    let pointers = [ptr::from_ref(&password), ptr::null()];
    let (code, answers) = conversed(&pointers, Answering::default());
    assert_eq!((code, answers.len()), (PAM_CONV_ERR, 0));
    let pointers = [ptr::from_ref(&password), ptr::from_ref(&password)];
    let given_up = Answering {
        gives_up: Some(1),
        ..Answering::default()
    };
    let (code, answers) = conversed(&pointers, given_up);
    assert_eq!((code, answers.len()), (PAM_CONV_ERR, 0));
    let mut conversation: Box<dyn Conversation> = Box::new(Answering::default());
    let mut responses: *mut pam_response = ptr::null_mut();
    let data = (&raw mut conversation).cast();
    // SAFETY: null where PAM passes arrays, which is refused.
    unsafe {
        assert_eq!(
            converse(1, ptr::null(), &raw mut responses, data),
            PAM_CONV_ERR
        );
        assert_eq!(
            converse(1, pointers.as_ptr(), ptr::null_mut(), data),
            PAM_CONV_ERR
        );
    }
    assert!(responses.is_null());
}

#[test]
fn a_conversation_that_panics_answers_a_conversation_error() {
    let password = message(PAM_PROMPT_ECHO_OFF, c"Password: ");
    let pointers = [ptr::from_ref(&password), ptr::from_ref(&password)];
    let panicking = Answering {
        panics: Some(1),
        ..Answering::default()
    };
    let (code, answers) = conversed(&pointers, panicking);
    assert_eq!((code, answers.len()), (PAM_CONV_ERR, 0));
}
