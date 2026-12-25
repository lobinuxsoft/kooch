// Rays without ray queries (#2151, #2166): only the terrain's field stands in for webgiya's BVH, so
// a mesh is invisible to them and the sky shows through it.
fn ray_hit(ray: Ray) -> RayHit {
    if !ray.ground {
        return ray_met(-1.0);
    }
    let ground = terrain_trace(ray.origin, ray.dir, ray.reach);
    if ground.t < 0.0 || ray.shadow {
        return ray_met(ground.t);
    }
    return terrain_surface(ground, ray.dir);
}
