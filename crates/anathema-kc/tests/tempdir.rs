//! The scratch folders of the tests must be gone when their test is over: /tmp is memory on the test machines.

mod support;

#[test]
fn a_panicking_test_leaves_no_folder_even_without_write_permission() {
    let (tx, rx) = std::sync::mpsc::channel();
    let test = std::thread::spawn(move || {
        let d = support::temp_dir("cleanup");
        let locked = d.join("sub/locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(locked.join("file"), b"x").unwrap();
        for p in [&locked, &d.join("sub")] {
            let mut mode = std::fs::metadata(p).unwrap().permissions();
            mode.set_readonly(true);
            std::fs::set_permissions(p, mode).unwrap();
        }
        tx.send(d).unwrap();
        panic!("on purpose");
    });
    assert!(test.join().is_err());
    let d = rx.recv().unwrap();
    assert!(!d.exists(), "left behind: {}", d.display());
}
