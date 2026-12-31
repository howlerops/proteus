use serde::{Deserialize, Serialize};

/// What people may change without writing code. Read from the deployed commit, never from an edit.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Policy {
    /// Attribute and object keys whose string values are shown to people.
    pub words: Vec<String>,
    /// Functions whose plain string arguments are class names.
    pub class_functions: Vec<String>,
    /// Approved style choices. At most one option of each look is on at a time.
    pub looks: Vec<Look>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Look {
    pub name: String,
    pub options: Vec<LookOption>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct LookOption {
    pub name: String,
    pub class: String,
}

impl Policy {
    pub fn is_word_key(&self, key: &str) -> bool {
        self.words.iter().any(|w| w == key)
    }
    pub fn is_class_function(&self, name: &str) -> bool {
        self.class_functions.iter().any(|w| w == name)
    }
    pub fn look(&self, name: &str) -> Option<&Look> {
        self.looks.iter().find(|l| l.name == name)
    }
    pub fn allows_class(&self, token: &str) -> bool {
        self.looks.iter().flat_map(|l| &l.options).any(|o| o.class == token)
    }
}

impl Default for Policy {
    /// Words React apps commonly pass as props, and a small set of Tailwind choices.
    fn default() -> Self {
        let words = [
            "title",
            "alt",
            "placeholder",
            "aria-label",
            "aria-description",
            "label",
            "heading",
            "header",
            "subtitle",
            "description",
            "caption",
            "message",
            "hint",
            "helperText",
            "emptyText",
            "tooltip",
            "text",
            "children",
        ];
        let looks: [(&str, &[(&str, &str)]); 6] = [
            (
                "Text size",
                &[
                    ("Extra small", "text-xs"),
                    ("Small", "text-sm"),
                    ("Normal", "text-base"),
                    ("Large", "text-lg"),
                    ("Extra large", "text-xl"),
                    ("Heading", "text-2xl"),
                    ("Big heading", "text-3xl"),
                ],
            ),
            ("Text weight", &[("Normal", "font-normal"), ("Medium", "font-medium"), ("Semibold", "font-semibold"), ("Bold", "font-bold")]),
            ("Text color", &[("Default", "text-foreground"), ("Muted", "text-muted-foreground"), ("Warning", "text-destructive")]),
            ("Alignment", &[("Left", "text-left"), ("Center", "text-center"), ("Right", "text-right")]),
            ("Space inside", &[("None", "p-0"), ("Small", "p-2"), ("Medium", "p-4"), ("Large", "p-6")]),
            ("Corners", &[("Square", "rounded-none"), ("Slightly round", "rounded-md"), ("Round", "rounded-xl"), ("Pill", "rounded-full")]),
        ];
        Self {
            words: words.map(String::from).to_vec(),
            class_functions: ["cn", "clsx", "cx", "twMerge"].map(String::from).to_vec(),
            looks: looks
                .iter()
                .map(|(name, options)| Look {
                    name: (*name).into(),
                    options: options.iter().map(|(n, c)| LookOption { name: (*n).into(), class: (*c).into() }).collect(),
                })
                .collect(),
        }
    }
}
