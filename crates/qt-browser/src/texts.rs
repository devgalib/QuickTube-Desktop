//! Every text of the browser window, in English and Bengali. The window's page gets the whole list.
pub const ALL: [(&str, &str); 45] = [
    ("Back", "পেছনে"),
    ("Forward", "সামনে"),
    ("Reload", "আবার লোড করুন"),
    ("Stop", "থামান"),
    ("Search or type an address", "খুঁজুন বা ঠিকানা লিখুন"),
    ("New tab", "নতুন ট্যাব"),
    ("Close tab", "ট্যাব বন্ধ করুন"),
    ("Save page", "পেজ সেভ করুন"),
    ("Saved", "সেভ করা আছে"),
    ("Download", "ডাউনলোড"),
    ("Download all on this page", "এই পেজের সব ডাউনলোড করুন"),
    ("Video found", "ভিডিও পাওয়া গেছে"),
    ("More", "আরও"),
    ("Close", "বন্ধ করুন"),
    ("Sites", "সাইট"),
    ("Saved pages", "সেভ করা পেজ"),
    ("History", "ইতিহাস"),
    ("Copy link", "লিংক কপি করুন"),
    ("Link copied", "লিংক কপি হয়েছে"),
    ("Sign out everywhere", "সব জায়গা থেকে সাইন আউট করুন"),
    ("Sign out of every site and delete their cookies?", "সব সাইট থেকে সাইন আউট করে তাদের কুকি মুছে ফেলবেন?"),
    ("Signed out of every site", "সব সাইট থেকে সাইন আউট হয়েছে"),
    ("Sign out", "সাইন আউট"),
    ("Cancel", "বাতিল"),
    ("Clear history", "ইতিহাস মুছুন"),
    ("Clear the whole history?", "পুরো ইতিহাস মুছে ফেলবেন?"),
    ("Clear", "মুছুন"),
    ("Remove", "সরান"),
    ("No saved pages yet", "এখনো কোনো পেজ সেভ করা নেই"),
    ("Press the bookmark beside the address to keep a page here", "পেজ এখানে রাখতে ঠিকানার পাশের বুকমার্কে চাপুন"),
    ("No history yet", "এখনো কোনো ইতিহাস নেই"),
    ("Pages you visit in this window are listed here", "এই উইন্ডোতে দেখা পেজগুলো এখানে থাকবে"),
    ("Sent to QuickTube", "QuickTube-এ পাঠানো হয়েছে"),
    ("QuickTube didn't start", "QuickTube চালু হয়নি"),
    ("No videos or posts found on this page", "এই পেজে কোনো ভিডিও বা পোস্ট পাওয়া যায়নি"),
    ("This page opened a window, which was blocked", "এই পেজ একটি উইন্ডো খুলতে চেয়েছিল, সেটি আটকানো হয়েছে"),
    ("Open it", "খুলুন"),
    ("Sign in", "সাইন ইন"),
    (
        "Sign in to a site here and QuickTube can download what your account can see. QuickTube never sees your password.",
        "এখানে কোনো সাইটে সাইন ইন করলে আপনার অ্যাকাউন্ট যা দেখতে পায় QuickTube তা ডাউনলোড করতে পারবে। QuickTube আপনার পাসওয়ার্ড দেখে না।",
    ),
    ("This link can't be opened here", "এই লিংক এখানে খোলা যায় না"),
    ("The browser couldn't save this. Is the disk full?", "ব্রাউজার এটি সেভ করতে পারেনি। ডিস্ক কি ভর্তি?"),
    ("Loading", "লোড হচ্ছে"),
    ("Play the video first, then press Download", "আগে ভিডিওটি চালান, তারপর ডাউনলোডে চাপুন"),
    ("Close window", "উইন্ডো বন্ধ করুন"),
    ("Browser", "ব্রাউজার"),
];

/// In the user's language.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn tr(text: &'static str, language: &str) -> &'static str {
    ALL.iter().find(|(en, _)| *en == text && language == "bn").map_or(text, |p| p.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_text_the_window_uses_is_in_the_list() {
        let known = |t: &str| ALL.iter().any(|(en, bn)| *en == t && !bn.is_empty());
        let mut n = 0;
        for (source, open, close) in [
            (include_str!("window.html"), "t('", "')"),
            (include_str!("window.html"), "data-t=\"", "\""),
            (include_str!("view.rs"), "say(\"", "\""),
            (include_str!("view.rs"), "tr(\"", "\""),
        ] {
            let parts: Vec<&str> = source.split(open).collect();
            for (before, part) in parts.iter().zip(&parts[1..]) {
                // "createElement('" ends the same way.
                if before.ends_with(char::is_alphanumeric) {
                    continue;
                }
                let t = part.split(close).next().unwrap().replace("\\'", "'");
                assert!(known(&t), "{t}");
                n += 1;
            }
        }
        assert!(n > 30, "{n}");
        assert_eq!(tr("Back", "bn"), "পেছনে");
        assert_eq!(tr("Back", "en"), "Back");
    }
}
