use super::*;

fn sphere(row: &MeshInstance) -> (Vec3, f32) {
    (Vec3::from_array([row.transform[3][0], 0.0, 0.0]), 1.0)
}

fn at(x: f32) -> MeshInstance {
    MeshInstance::new(glam::Mat4::from_translation(Vec3::X * x), 0, 0)
}

#[test]
fn a_still_row_moves_nothing() {
    let mut casters = Casters::default();
    let rows = [at(1.0), at(2.0)];
    casters.update(&rows, 0, &[0, 1], DVec3::ZERO, sphere, |_| false);
    let stamp = casters.bounds()[0].hash;
    casters.update(&rows, 0, &[1], DVec3::ZERO, sphere, |_| false);
    assert_eq!(casters.bounds()[0].hash, stamp);
    assert_eq!(casters.moved(), &[[2.0, 0.0, 0.0, 1.0]; 2]);
}

#[test]
fn a_dropped_row_moves_its_bounds() {
    let mut casters = Casters::default();
    casters.update(&[at(1.0), at(2.0)], 0, &[0, 1], DVec3::ZERO, sphere, |_| {
        false
    });
    casters.update(&[at(1.0)], 0, &[], DVec3::ZERO, sphere, |_| false);
    assert_eq!(casters.moved(), &[[2.0, 0.0, 0.0, 1.0]]);
    assert_eq!(casters.bounds().len(), 1);
}

#[test]
fn a_rebase_moves_nothing() {
    let mut casters = Casters::default();
    casters.update(&[at(1.0)], 0, &[0], DVec3::ZERO, sphere, |_| false);
    casters.update(&[at(-2047.0)], 0, &[0], DVec3::X * 2048.0, sphere, |_| {
        false
    });
    assert!(casters.moved().is_empty());
}

/// The region's rows lead and are never diffed: a moving scene row must replace its own sphere.
#[test]
fn a_reserved_lead_keeps_rows() {
    let mut casters = Casters::default();
    let rows = [at(0.0), at(0.0), at(1.0)];
    casters.update(&rows, 2, &[2], DVec3::ZERO, sphere, |_| false);
    casters.update(
        &[at(0.0), at(0.0), at(5.0)],
        2,
        &[2],
        DVec3::ZERO,
        sphere,
        |_| false,
    );
    assert_eq!(casters.bounds().len(), 1);
    assert_eq!(
        casters.moved(),
        &[[1.0, 0.0, 0.0, 1.0], [5.0, 0.0, 0.0, 1.0]]
    );
}
