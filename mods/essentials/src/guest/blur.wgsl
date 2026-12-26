// param(0) is the yaw and param(1) the pitch the view turned while the shutter was open.

// The direction seen at uv, from a point far enough for precision and near enough to be finite.
fn direction(uv: vec2<f32>) -> vec3<f32> {
    let world = frame.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, 0.001, 1.0);
    return world.xyz / world.w - frame.eye.xyz;
}

// v turned by angle around the unit vector axis.
fn turned(v: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    return v * c + cross(axis, v) * sin(angle) + axis * dot(axis, v) * (1.0 - c);
}

fn effect(uv: vec2<f32>) -> vec3<f32> {
    let right = normalize(direction(vec2<f32>(1.0, 0.5)) - direction(vec2<f32>(0.0, 0.5)));
    let before = turned(turned(direction(uv), right, -param(1u)), vec3<f32>(0.0, 1.0, 0.0), -param(0u));
    // The turn is capped well below the edge of the view, so this stays in front of the camera.
    let step = (world_to_uv(frame.eye.xyz + before).xy - uv) * 0.125;
    var color = scene(uv);
    color += scene(uv + step) + scene(uv - step);
    color += scene(uv + step * 2.0) + scene(uv - step * 2.0);
    color += scene(uv + step * 3.0) + scene(uv - step * 3.0);
    color += scene(uv + step * 4.0) + scene(uv - step * 4.0);
    return color / 9.0;
}
