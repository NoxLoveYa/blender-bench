//! The words and `--name value` options of one command. What the command does not know is an error.

use std::str::FromStr;

use bench::Result;

pub struct Args {
    words: Vec<String>,
    options: Vec<(String, String)>,
}

impl Args {
    pub fn parse(argv: Vec<String>, known: &[&str]) -> Result<Self> {
        let (mut words, mut options) = (Vec::new(), Vec::new());
        let mut argv = argv.into_iter();
        while let Some(arg) = argv.next() {
            if let Some(name) = arg.strip_prefix("--") {
                if !known.contains(&name) {
                    return Err(format!("unknown option {arg}"));
                }
                match argv.next() {
                    Some(value) if !value.starts_with("--") => {
                        options.push((name.into(), value));
                    }
                    _ => return Err(format!("{arg} needs a value")),
                }
            } else {
                words.push(arg);
            }
        }
        Ok(Self { words, options })
    }

    pub fn all(&self, name: &str) -> Vec<&str> {
        self.options
            .iter()
            .filter(|(n, _)| n == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    pub fn get(&self, name: &str) -> Result<Option<&str>> {
        match self.all(name)[..] {
            [] => Ok(None),
            [value] => Ok(Some(value)),
            _ => Err(format!("--{name} is given twice")),
        }
    }

    pub fn need(&self, name: &str) -> Result<&str> {
        self.get(name)?
            .ok_or_else(|| format!("--{name} is missing"))
    }

    pub fn number<T: FromStr>(&self, name: &str) -> Result<Option<T>> {
        self.get(name)?
            .map(|value| {
                value
                    .parse()
                    .map_err(|_| format!("--{name}: \"{value}\" is not a number it can take"))
            })
            .transpose()
    }

    /// For a command without words.
    pub fn none(&self) -> Result<()> {
        match self.words.first() {
            None => Ok(()),
            Some(word) => Err(format!("unexpected \"{word}\"")),
        }
    }

    pub fn optional_word(&self) -> Result<Option<&str>> {
        match &self.words[..] {
            [] => Ok(None),
            [word] => Ok(Some(word)),
            [_, extra, ..] => Err(format!("unexpected \"{extra}\"")),
        }
    }

    /// The one word of a command, such as the id of a benchmark.
    pub fn word(&self, what: &str) -> Result<&str> {
        self.optional_word()?
            .ok_or_else(|| format!("{what} is missing"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Args> {
        Args::parse(
            line.split_whitespace().map(String::from).collect(),
            &["view", "by"],
        )
    }

    #[test]
    fn what_a_command_does_not_know_is_an_error() {
        let args = parse("x --view a --view b --by me").unwrap();
        assert_eq!(args.word("id"), Ok("x"));
        assert_eq!(args.all("view"), ["a", "b"]);
        assert_eq!(args.need("by"), Ok("me"));
        assert!(args.get("view").is_err());
        assert!(args.none().is_err());
        assert!(parse("--parallel 2").is_err());
        assert!(parse("--by").is_err());
        assert!(parse("--by --view a").is_err());
        assert!(parse("a b").unwrap().word("id").is_err());
        assert!(parse("--by x").unwrap().number::<u32>("by").is_err());
    }
}
