use fln::functor::{ValueF, ana, cata, cata_owned, embed, hylo, para, project, project_ref};
use fln::{Value, parse_text, render_text};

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
