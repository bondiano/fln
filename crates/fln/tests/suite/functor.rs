use fln::functor::{
    SpannedValueKindF, ValueF, ana, cata, cata_owned, cata_spanned, embed, hylo, para,
    para_spanned, project, project_ref, project_spanned_ref, try_ana, try_cata, try_cata_owned,
    try_cata_spanned, try_hylo, try_para, try_para_spanned,
};
use fln::{Span, Value, parse_spanned, parse_text, render_text};

#[test]
fn project_embed_and_try_map() {
    let ast = parse_text("t", r#"User { name = "Ada"; scores = [1, 2] }"#).expect("valid");
    assert_eq!(embed(project(ast.clone())), ast);

    let layer = project_ref(&ast);
    let mapped = layer
        .try_map(|child| Ok::<String, ()>(render_text(child)))
        .expect("ok");
    assert_eq!(
        mapped,
        ValueF::Constructor {
            path: Vec::new(),
            name: "User".to_owned(),
            args: vec![r#"{ name = "Ada"; scores = [1, 2] }"#.to_owned()],
        },
    );

    let short_circuit: Result<ValueF<i32>, &str> =
        ValueF::List(vec![1, 2, 3]).try_map(|n| if n == 2 { Err("stop") } else { Ok(n) });
    assert_eq!(short_circuit, Err("stop"));
}

#[test]
fn cata_and_cata_owned_sum_integers() {
    let ast = parse_text("nums", "Node (1, [2, 3]) { a = 4; b = Leaf 5 }").expect("valid");
    let sum_ref: i128 = cata(&ast, &mut |layer| match layer {
        ValueF::Int(n) => n,
        ValueF::Tuple(xs) | ValueF::List(xs) | ValueF::Constructor { args: xs, .. } => {
            xs.into_iter().sum()
        }
        ValueF::Record(fs) => fs.into_iter().map(|(_, v)| v).sum(),
        _ => 0,
    });
    assert_eq!(sum_ref, 15);

    let sum_owned: i128 = cata_owned(ast, &mut |layer| match layer {
        ValueF::Int(n) => n,
        ValueF::Tuple(xs) | ValueF::List(xs) | ValueF::Constructor { args: xs, .. } => {
            xs.into_iter().sum()
        }
        ValueF::Record(fs) => fs.into_iter().map(|(_, v)| v).sum(),
        _ => 0,
    });
    assert_eq!(sum_owned, 15);
}

#[test]
fn para_evaluates_ml_arithmetic_tree() {
    let expr = parse_text("calc", "Add (Mul 2 3) (Neg 4)").expect("valid");
    let result: Result<i128, String> = para(&expr, &mut |layer| match layer {
        ValueF::Int(n) => Ok(n),
        ValueF::Constructor { name, args, .. } => {
            let vals: Vec<i128> = args
                .into_iter()
                .map(|(_, res)| res)
                .collect::<Result<_, _>>()?;
            match (name.as_str(), vals.as_slice()) {
                ("Add", [a, b]) => Ok(a + b),
                ("Mul", [a, b]) => Ok(a * b),
                ("Neg", [a]) => Ok(-a),
                _ => Err(format!("unknown constructor {name}")),
            }
        }
        _ => Err("unsupported node".into()),
    });
    assert_eq!(result, Ok(2));

    // Verify original subtree reference is intact inside `para`.
    let depth_checked: bool = para(&expr, &mut |layer| match layer {
        ValueF::Constructor { args, .. } => args
            .iter()
            .all(|(orig, ok)| *ok && matches!(orig, Value::Int(_) | Value::Constructor(_))),
        _ => true,
    });
    assert!(depth_checked);
}

#[test]
fn ana_and_hylo_build_and_fuse_trees() {
    let tree = ana(2_i128, &mut |n| {
        if n <= 0 {
            ValueF::Int(1)
        } else {
            ValueF::Constructor {
                path: Vec::new(),
                name: "Branch".to_owned(),
                args: vec![n - 1, n - 1],
            }
        }
    });
    assert_eq!(render_text(&tree), "Branch (Branch 1 1) (Branch 1 1)");

    let leaf_sum: i128 = hylo(
        3_i128,
        &mut |n| {
            if n <= 0 {
                ValueF::Int(1)
            } else {
                ValueF::List(vec![n - 1, n - 1])
            }
        },
        &mut |layer| match layer {
            ValueF::Int(n) => n,
            ValueF::List(xs) => xs.into_iter().sum(),
            _ => 0,
        },
    );
    assert_eq!(leaf_sum, 8);
}

#[test]
fn fallible_schemes_and_spanned_value_f() {
    let char_val = Value::Char('k');
    assert_eq!(embed(project(char_val.clone())), char_val);
    assert_eq!(project_ref(&char_val), ValueF::Char('k'));

    // `try_cata` and `try_cata_owned` short-circuit on the first error.
    let ast = parse_text("nums", "[1, -5, 3]").expect("parses");
    let mut visited = 0_usize;
    let res: Result<i128, String> = try_cata(&ast, &mut |layer| {
        visited += 1;
        match layer {
            ValueF::Int(n) if n < 0 => Err(format!("negative: {n}")),
            ValueF::Int(n) => Ok(n),
            ValueF::List(xs) => Ok(xs.into_iter().sum()),
            _ => Ok(0),
        }
    });
    assert_eq!(res, Err("negative: -5".to_owned()));
    assert_eq!(visited, 2, "must short-circuit before visiting 3");

    let owned_res: Result<i128, &str> = try_cata_owned(ast.clone(), &mut |layer| match layer {
        ValueF::Int(n) if n < 0 => Err("neg"),
        ValueF::Int(n) => Ok(n),
        ValueF::List(xs) => Ok(xs.into_iter().sum()),
        _ => Ok(0),
    });
    assert_eq!(owned_res, Err("neg"));

    // `try_para`
    let para_res: Result<usize, &str> = try_para(&ast, &mut |layer| match layer {
        ValueF::Int(n) if n < 0 => Err("bad"),
        ValueF::List(xs) => Ok(xs.len()),
        _ => Ok(1),
    });
    assert_eq!(para_res, Err("bad"));

    // `try_ana` and `try_hylo`
    let bad_ana = try_ana(2_i32, &mut |n| {
        if n == 0 {
            Err("hit zero")
        } else {
            Ok(ValueF::List(vec![n - 1]))
        }
    });
    assert_eq!(bad_ana, Err("hit zero"));

    let ok_hylo: Result<i128, &str> = try_hylo(
        2_i32,
        &mut |n| {
            if n <= 0 {
                Ok(ValueF::Int(3))
            } else {
                Ok(ValueF::List(vec![n - 1, n - 1]))
            }
        },
        &mut |layer| match layer {
            ValueF::Int(n) => Ok(n),
            ValueF::List(xs) => Ok(xs.into_iter().sum()),
            _ => Err("unexpected"),
        },
    );
    assert_eq!(ok_hylo, Ok(12));

    // Spanned schemes: `project_spanned_ref`, `cata_spanned`, `try_cata_spanned`, `para_spanned`,
    // `try_para_spanned`.
    let src = "{ a = 'x'; b = [10, 20] }";
    let sp = parse_spanned("sp", src).expect("spanned");
    assert!(matches!(
        project_spanned_ref(&sp).kind,
        SpannedValueKindF::Record(_)
    ));

    let int_spans: Vec<(i128, Span)> = cata_spanned(&sp, &mut |layer| match layer.kind {
        SpannedValueKindF::Int { value, .. } => vec![(value, layer.span)],
        SpannedValueKindF::List(xs)
        | SpannedValueKindF::Tuple(xs)
        | SpannedValueKindF::Constructor { args: xs, .. } => xs.into_iter().flatten().collect(),
        SpannedValueKindF::Record(fs) => fs.into_iter().flat_map(|f| f.value).collect(),
        _ => Vec::new(),
    });
    assert_eq!(int_spans.len(), 2);
    assert_eq!(&src[int_spans[0].1.range()], "10");
    assert_eq!(&src[int_spans[1].1.range()], "20");

    let sp_err: Result<(), Span> = try_cata_spanned(&sp, &mut |layer| match layer.kind {
        SpannedValueKindF::Int { value: 20, .. } => Err(layer.span),
        _ => Ok(()),
    });
    let err_span = sp_err.expect_err("20 rejected");
    assert_eq!(&src[err_span.range()], "20");

    let char_count: usize = para_spanned(&sp, &mut |layer| match layer.kind {
        SpannedValueKindF::Char { .. } => 1,
        SpannedValueKindF::Record(fs) => fs.into_iter().map(|f| f.value.1).sum(),
        SpannedValueKindF::List(xs) => xs.into_iter().map(|(_, c)| c).sum(),
        _ => 0,
    });
    assert_eq!(char_count, 1);

    let para_err: Result<usize, Span> = try_para_spanned(&sp, &mut |layer| match layer.kind {
        SpannedValueKindF::Char { value: 'x', .. } => Err(layer.span),
        _ => Ok(0),
    });
    assert_eq!(&src[para_err.expect_err("char err").range()], "'x'");
}

#[test]
fn recursion_schemes_handle_deep_nesting_iteratively() {
    const DEPTH: usize = 15_000;

    let deep = ana(DEPTH, &mut |n| {
        if n == 0 {
            ValueF::Int(1)
        } else {
            ValueF::List(vec![n - 1])
        }
    });

    let count_ref: usize = cata(&deep, &mut |layer| match layer {
        ValueF::Int(_) => 1,
        ValueF::List(xs) => 1 + xs.into_iter().sum::<usize>(),
        _ => 0,
    });
    assert_eq!(count_ref, DEPTH + 1);

    let count_para: usize = para(&deep, &mut |layer| match layer {
        ValueF::Int(_) => 1,
        ValueF::List(xs) => 1 + xs.into_iter().map(|(_, c)| c).sum::<usize>(),
        _ => 0,
    });
    assert_eq!(count_para, DEPTH + 1);

    let count_owned: usize = cata_owned(deep, &mut |layer| match layer {
        ValueF::Int(_) => 1,
        ValueF::List(xs) => 1 + xs.into_iter().sum::<usize>(),
        _ => 0,
    });
    assert_eq!(count_owned, DEPTH + 1);

    let count_hylo: usize = hylo(
        DEPTH,
        &mut |n| {
            if n == 0 {
                ValueF::Int(1)
            } else {
                ValueF::List(vec![n - 1])
            }
        },
        &mut |layer| match layer {
            ValueF::Int(_) => 1,
            ValueF::List(xs) => 1 + xs.into_iter().sum::<usize>(),
            _ => 0,
        },
    );
    assert_eq!(count_hylo, DEPTH + 1);

    let mut deep_sp = fln::SpannedValue::new(fln::SpannedValueKind::Unit, Span::new(0, 2));
    for _ in 0..DEPTH {
        deep_sp =
            fln::SpannedValue::new(fln::SpannedValueKind::List(vec![deep_sp]), Span::new(0, 2));
    }
    let sp_cata: usize = cata_spanned(&deep_sp, &mut |layer| match layer.kind {
        SpannedValueKindF::Unit => 1,
        SpannedValueKindF::List(xs) => 1 + xs.into_iter().sum::<usize>(),
        _ => 0,
    });
    assert_eq!(sp_cata, DEPTH + 1);

    let sp_para: usize = para_spanned(&deep_sp, &mut |layer| match layer.kind {
        SpannedValueKindF::Unit => 1,
        SpannedValueKindF::List(xs) => 1 + xs.into_iter().map(|(_, c)| c).sum::<usize>(),
        _ => 0,
    });
    assert_eq!(sp_para, DEPTH + 1);
}
