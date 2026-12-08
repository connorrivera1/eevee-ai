fn main() {
    let path = eevee_runtime::follow_up::FollowUps::path().expect("vault");
    let loops = eevee_runtime::follow_up::FollowUps::load_from(&path);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    println!("loaded {} open loops", loops.promises.len());
    match loops.most_overdue(now) {
        Some(p) => println!("would raise: {}", p.observed(now)),
        None => println!("nothing overdue yet"),
    }
}
