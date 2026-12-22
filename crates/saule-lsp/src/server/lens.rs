//! Code lenses: "Run" over each test and group (`saule_ast::test_items`),
//! and "Run all" over a file that has tests. The lens carries a command an
//! editor plugin runs itself, with the document and the test's full name:
//! `saule.runTest` (`saule test FILE --filter NAME --exact`) and
//! `saule.runTestFile` (`saule test FILE`).

use saule_ast::TestKind;
use tower_lsp_server::ls_types::{CodeLens, Command, Range, Uri};

use crate::line_index::LineIndex;

use super::Backend;

/// The command a "Run" lens over one test or group asks for.
pub(crate) const RUN_TEST: &str = "saule.runTest";
/// The command the "Run all" lens at the top of a file asks for.
pub(crate) const RUN_TEST_FILE: &str = "saule.runTestFile";

impl Backend {
    pub(super) async fn code_lenses(&self, uri: &Uri) -> Option<Vec<CodeLens>> {
        let entry = self.docs.get(uri.as_str())?;
        let source = entry.source.clone();
        drop(entry);

        let module = self.syntax(uri, &source);
        Some(lenses(uri, &saule_ast::test_items(&module), &source))
    }
}

fn lenses(uri: &Uri, items: &[saule_ast::TestItem], source: &str) -> Vec<CodeLens> {
    if items.is_empty() {
        return Vec::new();
    }
    let idx = LineIndex::new(source);
    let at = |start: usize| {
        let p = idx.position(source, start);
        Range::new(p, p)
    };
    let document = serde_json::Value::String(uri.to_string());
    let mut out = vec![CodeLens {
        range: at(items[0].span.start),
        command: Some(Command {
            title: "▶ Run all tests in file".to_string(),
            command: RUN_TEST_FILE.to_string(),
            arguments: Some(vec![document.clone()]),
        }),
        data: None,
    }];
    for item in items {
        let title = match item.kind {
            TestKind::Group => "▶ Run group",
            TestKind::Block | TestKind::Function => "▶ Run test",
        };
        out.push(CodeLens {
            range: at(item.span.start),
            command: Some(Command {
                title: title.to_string(),
                command: RUN_TEST.to_string(),
                arguments: Some(vec![
                    document.clone(),
                    serde_json::Value::String(item.name.clone()),
                ]),
            }),
            data: None,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(source: &str) -> Vec<saule_ast::TestItem> {
        let tokens = saule_lexer::Lexer::new(source).tokenize().unwrap();
        saule_ast::test_items(&saule_parser::parse(tokens).unwrap())
    }

    #[test]
    fn a_lens_runs_each_test_and_group_and_the_whole_file() {
        let source = "describe \"Cart\" do\n  test \"adds\" do\n  end\nend\nfn test_old()\nend\n";
        let uri = "file:///p/tests/cart_test.sau".parse::<Uri>().unwrap();
        let found = lenses(&uri, &items(source), source);
        let shown: Vec<(u32, String, Option<String>)> = found
            .iter()
            .map(|l| {
                let c = l.command.as_ref().unwrap();
                let name = c
                    .arguments
                    .as_ref()
                    .unwrap()
                    .get(1)
                    .and_then(|v| v.as_str())
                    .map(String::from);
                (l.range.start.line, c.title.clone(), name)
            })
            .collect();
        assert_eq!(
            shown,
            vec![
                (0, "▶ Run all tests in file".to_string(), None),
                (0, "▶ Run group".to_string(), Some("Cart".to_string())),
                (1, "▶ Run test".to_string(), Some("Cart › adds".to_string())),
                (4, "▶ Run test".to_string(), Some("test_old".to_string())),
            ]
        );
    }

    #[test]
    fn a_file_without_tests_has_no_lenses() {
        let uri = "file:///p/src/main.sau".parse::<Uri>().unwrap();
        assert!(lenses(&uri, &items("fn main()\nend\n"), "fn main()\nend\n").is_empty());
    }
}
