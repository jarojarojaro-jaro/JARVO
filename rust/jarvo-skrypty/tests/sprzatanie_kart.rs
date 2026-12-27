use std::path::Path;

#[test]
fn automat_hermesa_nie_przepisuje_ani_nie_wznawia_zadan() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let plik = std::fs::read_to_string(repo.join("profiles/_host/config.yaml")).unwrap();
    let host = jarvo_build::yaml::parsuj(&plik).unwrap();
    assert_eq!(host["kanban"]["auto_decompose"], false);
}
