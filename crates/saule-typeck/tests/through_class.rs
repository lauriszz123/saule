//! A member read through its class (`Class.member`, or `self.member` in a
//! `static fn`, where `self` is the class): only static members are there
//! (lauriszz123/saule#157).

use saule_ast::Module;
use saule_typeck::{TypeCheckError, check};

fn parse(src: &str) -> Module {
    let tokens = saule_lexer::Lexer::new(src)
        .tokenize()
        .unwrap_or_else(|e| panic!("source should lex: {e:?}\n{src}"));
    saule_parser::parse(tokens).unwrap_or_else(|e| panic!("source should parse: {e:?}\n{src}"))
}

/// The messages of the errors about members read through a class.
fn through_class(src: &str) -> Vec<String> {
    let module = parse(src);
    let _ = saule_semantic::analyze(&module);
    check(&module)
        .iter()
        .filter_map(|e| match e {
            TypeCheckError::InvalidOperation { message, .. } if message.contains("read through an object") => {
                Some(message.clone())
            }
            _ => None,
        })
        .collect()
}

const CLASS: &str = "class A
  n: integer = 1
  static count: integer = 0
  fn init()
  end
  fn m() -> integer
    return 1
  end
  static fn make() -> A
    return A()
  end
";

#[test]
fn an_instance_field_through_self_in_a_static_fn_is_refused() {
    let src = format!("{CLASS}  static fn s() -> integer\n    return self.n\n  end\nend\n");
    let got = through_class(&src);
    assert_eq!(got.len(), 1, "{got:?}");
    assert!(got[0].contains("`n` is an instance field of `A`"), "{got:?}");
}

#[test]
fn an_instance_member_through_the_class_is_refused() {
    let src = format!("{CLASS}end\nprint(A.n)\nprint(A.m())\n");
    let got = through_class(&src);
    assert_eq!(got.len(), 2, "{got:?}");
    assert!(got[1].contains("`m` is an instance method of `A`"), "{got:?}");
}

#[test]
fn static_members_and_instance_ones_through_an_object_are_fine() {
    let src = format!(
        "{CLASS}  static fn s() -> integer\n    return self.count + A.count + A.make().n + self.make().m()\n  end\n  fn i() -> integer\n    return self.n + self.m()\n  end\nend\nlocal a = A()\nprint(a.n + A.count)\n"
    );
    assert_eq!(through_class(&src), Vec::<String>::new());
}

#[test]
fn a_static_method_named_as_an_instance_field_is_read_through_the_class() {
    let src = "class Item
  separator: boolean = false
  fn init()
  end
  static fn separator() -> Item
    return Item()
  end
end
print(Item.separator().separator)
";
    assert_eq!(through_class(src), Vec::<String>::new());
}

#[test]
fn a_local_named_as_a_class_is_read_as_the_local() {
    let src = format!("{CLASS}end\nlocal fn f(A: A) -> integer\n  return 0\nend\n");
    assert_eq!(through_class(&src), Vec::<String>::new());
}
