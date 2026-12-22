use std::collections::VecDeque;
use std::io::{self, BufRead, Write};

use rustpython_parser::{ast, Parse};

#[derive(Clone, Copy)]
enum Wezel<'a> {
    Stmt(&'a ast::Stmt),
    Expr(&'a ast::Expr),
    Arguments(&'a ast::Arguments),
    Arg(&'a ast::Arg),
    Keyword(&'a ast::Keyword),
    Comprehension(&'a ast::Comprehension),
    ExceptHandler(&'a ast::ExceptHandler),
    WithItem(&'a ast::WithItem),
    MatchCase(&'a ast::MatchCase),
    Pattern(&'a ast::Pattern),
    TypeParam(&'a ast::TypeParam),
}

fn dodaj_stmty<'a>(kolejka: &mut VecDeque<Wezel<'a>>, stmty: &'a [ast::Stmt]) {
    for stmt in stmty {
        kolejka.push_back(Wezel::Stmt(stmt));
    }
}

fn dodaj_wyrazy<'a>(kolejka: &mut VecDeque<Wezel<'a>>, wyrazy: &'a [ast::Expr]) {
    for wyraz in wyrazy {
        kolejka.push_back(Wezel::Expr(wyraz));
    }
}

fn dodaj_opcjonalny<'a>(kolejka: &mut VecDeque<Wezel<'a>>, wyraz: &'a Option<Box<ast::Expr>>) {
    if let Some(wyraz) = wyraz {
        kolejka.push_back(Wezel::Expr(&**wyraz));
    }
}

fn dodaj_argumenty<'a>(kolejka: &mut VecDeque<Wezel<'a>>, args: &'a ast::Arguments) {
    // Kolejność pól arguments jak w CPython: posonlyargs, args, vararg, kwonlyargs,
    // kw_defaults, kwarg, defaults (RustPython trzyma default przy ArgWithDefault).
    for arg in &args.posonlyargs {
        kolejka.push_back(Wezel::Arg(&arg.def));
    }
    for arg in &args.args {
        kolejka.push_back(Wezel::Arg(&arg.def));
    }
    if let Some(arg) = &args.vararg {
        kolejka.push_back(Wezel::Arg(&**arg));
    }
    for arg in &args.kwonlyargs {
        kolejka.push_back(Wezel::Arg(&arg.def));
    }
    for arg in &args.kwonlyargs {
        if let Some(default) = &arg.default {
            kolejka.push_back(Wezel::Expr(&**default));
        }
    }
    if let Some(arg) = &args.kwarg {
        kolejka.push_back(Wezel::Arg(&**arg));
    }
    for arg in args.posonlyargs.iter().chain(args.args.iter()) {
        if let Some(default) = &arg.default {
            kolejka.push_back(Wezel::Expr(&**default));
        }
    }
}

fn dodaj_dzieci<'a>(wezel: Wezel<'a>, kolejka: &mut VecDeque<Wezel<'a>>) {
    match wezel {
        Wezel::Stmt(stmt) => match stmt {
            ast::Stmt::FunctionDef(s) => {
                kolejka.push_back(Wezel::Arguments(&*s.args));
                dodaj_stmty(kolejka, &s.body);
                dodaj_wyrazy(kolejka, &s.decorator_list);
                dodaj_opcjonalny(kolejka, &s.returns);
                for typ in &s.type_params {
                    kolejka.push_back(Wezel::TypeParam(typ));
                }
            }
            ast::Stmt::AsyncFunctionDef(s) => {
                kolejka.push_back(Wezel::Arguments(&*s.args));
                dodaj_stmty(kolejka, &s.body);
                dodaj_wyrazy(kolejka, &s.decorator_list);
                dodaj_opcjonalny(kolejka, &s.returns);
                for typ in &s.type_params {
                    kolejka.push_back(Wezel::TypeParam(typ));
                }
            }
            ast::Stmt::ClassDef(s) => {
                dodaj_wyrazy(kolejka, &s.bases);
                for keyword in &s.keywords {
                    kolejka.push_back(Wezel::Keyword(keyword));
                }
                dodaj_stmty(kolejka, &s.body);
                dodaj_wyrazy(kolejka, &s.decorator_list);
                for typ in &s.type_params {
                    kolejka.push_back(Wezel::TypeParam(typ));
                }
            }
            ast::Stmt::Return(s) => dodaj_opcjonalny(kolejka, &s.value),
            ast::Stmt::Delete(s) => dodaj_wyrazy(kolejka, &s.targets),
            ast::Stmt::Assign(s) => {
                dodaj_wyrazy(kolejka, &s.targets);
                kolejka.push_back(Wezel::Expr(&*s.value));
            }
            ast::Stmt::TypeAlias(s) => {
                kolejka.push_back(Wezel::Expr(&*s.name));
                for typ in &s.type_params {
                    kolejka.push_back(Wezel::TypeParam(typ));
                }
                kolejka.push_back(Wezel::Expr(&*s.value));
            }
            ast::Stmt::AugAssign(s) => {
                kolejka.push_back(Wezel::Expr(&*s.target));
                kolejka.push_back(Wezel::Expr(&*s.value));
            }
            ast::Stmt::AnnAssign(s) => {
                kolejka.push_back(Wezel::Expr(&*s.target));
                kolejka.push_back(Wezel::Expr(&*s.annotation));
                dodaj_opcjonalny(kolejka, &s.value);
            }
            ast::Stmt::For(s) => {
                kolejka.push_back(Wezel::Expr(&*s.target));
                kolejka.push_back(Wezel::Expr(&*s.iter));
                dodaj_stmty(kolejka, &s.body);
                dodaj_stmty(kolejka, &s.orelse);
            }
            ast::Stmt::AsyncFor(s) => {
                kolejka.push_back(Wezel::Expr(&*s.target));
                kolejka.push_back(Wezel::Expr(&*s.iter));
                dodaj_stmty(kolejka, &s.body);
                dodaj_stmty(kolejka, &s.orelse);
            }
            ast::Stmt::While(s) => {
                kolejka.push_back(Wezel::Expr(&*s.test));
                dodaj_stmty(kolejka, &s.body);
                dodaj_stmty(kolejka, &s.orelse);
            }
            ast::Stmt::If(s) => {
                kolejka.push_back(Wezel::Expr(&*s.test));
                dodaj_stmty(kolejka, &s.body);
                dodaj_stmty(kolejka, &s.orelse);
            }
            ast::Stmt::With(s) => {
                for item in &s.items {
                    kolejka.push_back(Wezel::WithItem(item));
                }
                dodaj_stmty(kolejka, &s.body);
            }
            ast::Stmt::AsyncWith(s) => {
                for item in &s.items {
                    kolejka.push_back(Wezel::WithItem(item));
                }
                dodaj_stmty(kolejka, &s.body);
            }
            ast::Stmt::Match(s) => {
                kolejka.push_back(Wezel::Expr(&*s.subject));
                for case in &s.cases {
                    kolejka.push_back(Wezel::MatchCase(case));
                }
            }
            ast::Stmt::Raise(s) => {
                dodaj_opcjonalny(kolejka, &s.exc);
                dodaj_opcjonalny(kolejka, &s.cause);
            }
            ast::Stmt::Try(s) => {
                dodaj_stmty(kolejka, &s.body);
                for handler in &s.handlers {
                    kolejka.push_back(Wezel::ExceptHandler(handler));
                }
                dodaj_stmty(kolejka, &s.orelse);
                dodaj_stmty(kolejka, &s.finalbody);
            }
            ast::Stmt::TryStar(s) => {
                dodaj_stmty(kolejka, &s.body);
                for handler in &s.handlers {
                    kolejka.push_back(Wezel::ExceptHandler(handler));
                }
                dodaj_stmty(kolejka, &s.orelse);
                dodaj_stmty(kolejka, &s.finalbody);
            }
            ast::Stmt::Assert(s) => {
                kolejka.push_back(Wezel::Expr(&*s.test));
                dodaj_opcjonalny(kolejka, &s.msg);
            }
            ast::Stmt::Import(_)
            | ast::Stmt::ImportFrom(_)
            | ast::Stmt::Global(_)
            | ast::Stmt::Nonlocal(_)
            | ast::Stmt::Pass(_)
            | ast::Stmt::Break(_)
            | ast::Stmt::Continue(_) => {}
            ast::Stmt::Expr(s) => kolejka.push_back(Wezel::Expr(&*s.value)),
        },
        Wezel::Expr(expr) => match expr {
            ast::Expr::BoolOp(e) => dodaj_wyrazy(kolejka, &e.values),
            ast::Expr::NamedExpr(e) => {
                kolejka.push_back(Wezel::Expr(&*e.target));
                kolejka.push_back(Wezel::Expr(&*e.value));
            }
            ast::Expr::BinOp(e) => {
                kolejka.push_back(Wezel::Expr(&*e.left));
                kolejka.push_back(Wezel::Expr(&*e.right));
            }
            ast::Expr::UnaryOp(e) => kolejka.push_back(Wezel::Expr(&*e.operand)),
            ast::Expr::Lambda(e) => {
                kolejka.push_back(Wezel::Arguments(&*e.args));
                kolejka.push_back(Wezel::Expr(&*e.body));
            }
            ast::Expr::IfExp(e) => {
                kolejka.push_back(Wezel::Expr(&*e.test));
                kolejka.push_back(Wezel::Expr(&*e.body));
                kolejka.push_back(Wezel::Expr(&*e.orelse));
            }
            ast::Expr::Dict(e) => {
                for klucz in &e.keys {
                    if let Some(klucz) = klucz {
                        kolejka.push_back(Wezel::Expr(klucz));
                    }
                }
                dodaj_wyrazy(kolejka, &e.values);
            }
            ast::Expr::Set(e) => dodaj_wyrazy(kolejka, &e.elts),
            ast::Expr::ListComp(e) => {
                kolejka.push_back(Wezel::Expr(&*e.elt));
                for gen in &e.generators {
                    kolejka.push_back(Wezel::Comprehension(gen));
                }
            }
            ast::Expr::SetComp(e) => {
                kolejka.push_back(Wezel::Expr(&*e.elt));
                for gen in &e.generators {
                    kolejka.push_back(Wezel::Comprehension(gen));
                }
            }
            ast::Expr::DictComp(e) => {
                kolejka.push_back(Wezel::Expr(&*e.key));
                kolejka.push_back(Wezel::Expr(&*e.value));
                for gen in &e.generators {
                    kolejka.push_back(Wezel::Comprehension(gen));
                }
            }
            ast::Expr::GeneratorExp(e) => {
                kolejka.push_back(Wezel::Expr(&*e.elt));
                for gen in &e.generators {
                    kolejka.push_back(Wezel::Comprehension(gen));
                }
            }
            ast::Expr::Await(e) => kolejka.push_back(Wezel::Expr(&*e.value)),
            ast::Expr::Yield(e) => dodaj_opcjonalny(kolejka, &e.value),
            ast::Expr::YieldFrom(e) => kolejka.push_back(Wezel::Expr(&*e.value)),
            ast::Expr::Compare(e) => {
                kolejka.push_back(Wezel::Expr(&*e.left));
                dodaj_wyrazy(kolejka, &e.comparators);
            }
            ast::Expr::Call(e) => {
                kolejka.push_back(Wezel::Expr(&*e.func));
                dodaj_wyrazy(kolejka, &e.args);
                for keyword in &e.keywords {
                    kolejka.push_back(Wezel::Keyword(keyword));
                }
            }
            ast::Expr::FormattedValue(e) => {
                kolejka.push_back(Wezel::Expr(&*e.value));
                dodaj_opcjonalny(kolejka, &e.format_spec);
            }
            ast::Expr::JoinedStr(e) => dodaj_wyrazy(kolejka, &e.values),
            ast::Expr::Constant(_) | ast::Expr::Name(_) => {}
            ast::Expr::Attribute(e) => kolejka.push_back(Wezel::Expr(&*e.value)),
            ast::Expr::Subscript(e) => {
                kolejka.push_back(Wezel::Expr(&*e.value));
                kolejka.push_back(Wezel::Expr(&*e.slice));
            }
            ast::Expr::Starred(e) => kolejka.push_back(Wezel::Expr(&*e.value)),
            ast::Expr::List(e) => dodaj_wyrazy(kolejka, &e.elts),
            ast::Expr::Tuple(e) => dodaj_wyrazy(kolejka, &e.elts),
            ast::Expr::Slice(e) => {
                dodaj_opcjonalny(kolejka, &e.lower);
                dodaj_opcjonalny(kolejka, &e.upper);
                dodaj_opcjonalny(kolejka, &e.step);
            }
        },
        Wezel::Arguments(args) => dodaj_argumenty(kolejka, args),
        Wezel::Arg(arg) => dodaj_opcjonalny(kolejka, &arg.annotation),
        Wezel::Keyword(keyword) => kolejka.push_back(Wezel::Expr(&keyword.value)),
        Wezel::Comprehension(comp) => {
            kolejka.push_back(Wezel::Expr(&comp.target));
            kolejka.push_back(Wezel::Expr(&comp.iter));
            dodaj_wyrazy(kolejka, &comp.ifs);
        }
        Wezel::ExceptHandler(ast::ExceptHandler::ExceptHandler(handler)) => {
            dodaj_opcjonalny(kolejka, &handler.type_);
            dodaj_stmty(kolejka, &handler.body);
        }
        Wezel::WithItem(item) => {
            kolejka.push_back(Wezel::Expr(&item.context_expr));
            dodaj_opcjonalny(kolejka, &item.optional_vars);
        }
        Wezel::MatchCase(case) => {
            kolejka.push_back(Wezel::Pattern(&case.pattern));
            dodaj_opcjonalny(kolejka, &case.guard);
            dodaj_stmty(kolejka, &case.body);
        }
        Wezel::Pattern(pattern) => match pattern {
            ast::Pattern::MatchValue(p) => kolejka.push_back(Wezel::Expr(&*p.value)),
            ast::Pattern::MatchSingleton(_) | ast::Pattern::MatchStar(_) => {}
            ast::Pattern::MatchSequence(p) => {
                for wzor in &p.patterns {
                    kolejka.push_back(Wezel::Pattern(wzor));
                }
            }
            ast::Pattern::MatchMapping(p) => {
                dodaj_wyrazy(kolejka, &p.keys);
                for wzor in &p.patterns {
                    kolejka.push_back(Wezel::Pattern(wzor));
                }
            }
            ast::Pattern::MatchClass(p) => {
                kolejka.push_back(Wezel::Expr(&*p.cls));
                for wzor in &p.patterns {
                    kolejka.push_back(Wezel::Pattern(wzor));
                }
                for wzor in &p.kwd_patterns {
                    kolejka.push_back(Wezel::Pattern(wzor));
                }
            }
            ast::Pattern::MatchAs(p) => {
                if let Some(wzor) = &p.pattern {
                    kolejka.push_back(Wezel::Pattern(&**wzor));
                }
            }
            ast::Pattern::MatchOr(p) => {
                for wzor in &p.patterns {
                    kolejka.push_back(Wezel::Pattern(wzor));
                }
            }
        },
        Wezel::TypeParam(typ) => match typ {
            ast::TypeParam::TypeVar(t) => {
                if let Some(bound) = &t.bound {
                    kolejka.push_back(Wezel::Expr(&**bound));
                }
            }
            ast::TypeParam::ParamSpec(_) | ast::TypeParam::TypeVarTuple(_) => {}
        },
    }
}

fn sprawdz_wywolanie(call: &ast::ExprCall, wynik: &mut Vec<(String, String)>) {
    let nazwa = match &*call.func {
        ast::Expr::Attribute(attr) => attr.attr.as_str(),
        ast::Expr::Name(name) => name.id.as_str(),
        _ => return,
    };
    if !matches!(nazwa, "open" | "remove" | "unlink" | "rmtree") {
        return;
    }
    let arg0 = match call.args.first() {
        Some(arg0) => arg0,
        None => return,
    };
    let stala = match arg0 {
        ast::Expr::Constant(stala) => stala,
        _ => return,
    };
    let wartosc = match &stala.value {
        ast::Constant::Str(wartosc) => wartosc,
        _ => return,
    };
    wynik.push((nazwa.to_owned(), wartosc.clone()));
}

fn zbierz_wywolania(suite: &ast::Suite) -> Vec<(String, String)> {
    let mut kolejka = VecDeque::new();
    for stmt in suite {
        kolejka.push_back(Wezel::Stmt(stmt));
    }
    let mut wynik = Vec::new();
    while let Some(wezel) = kolejka.pop_front() {
        if let Wezel::Expr(ast::Expr::Call(call)) = wezel {
            sprawdz_wywolanie(call, &mut wynik);
        }
        dodaj_dzieci(wezel, &mut kolejka);
    }
    wynik
}

fn main() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut wyjscie = io::BufWriter::new(stdout.lock());
    for linia in stdin.lock().lines() {
        let linia = match linia {
            Ok(linia) => linia,
            Err(_) => break,
        };
        let odpowiedz = match serde_json::from_str::<String>(&linia) {
            Ok(kod) => match <ast::Suite as Parse>::parse(&kod, "<stdin>") {
                Ok(suite) => Some(zbierz_wywolania(&suite)),
                Err(_) => None,
            },
            Err(_) => None,
        };
        let tekst = match odpowiedz {
            Some(wynik) => serde_json::to_string(&wynik).expect("JSON wyniku"),
            None => "null".to_owned(),
        };
        if writeln!(wyjscie, "{tekst}").is_err() {
            break;
        }
    }
    let _ = wyjscie.flush();
}
