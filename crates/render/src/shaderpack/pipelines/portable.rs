//! Rewrites pack modules that ask for more than the running API offers.

use naga::{Binding, Interpolation, TypeInner};

/// Turns every `noperspective` varying into a perspective one, so a pack still loads where the
/// qualifier does not exist. Fullscreen passes, whose `w` is 1, draw exactly the same.
pub(super) fn interpolate_with_perspective(module: &mut naga::Module) {
    for entry in &mut module.entry_points {
        for argument in &mut entry.function.arguments {
            perspective(&mut argument.binding);
        }
        if let Some(result) = &mut entry.function.result {
            perspective(&mut result.binding);
        }
    }
    let structs: Vec<_> = module
        .types
        .iter()
        .filter(|(_, ty)| {
            matches!(&ty.inner, TypeInner::Struct { members, .. }
                if members.iter().any(|member| linear(&member.binding)))
        })
        .map(|(handle, ty)| (handle, ty.clone()))
        .collect();
    for (handle, mut ty) in structs {
        if let TypeInner::Struct { members, .. } = &mut ty.inner {
            for member in members {
                perspective(&mut member.binding);
            }
        }
        module.types.replace(handle, ty);
    }
}

fn linear(binding: &Option<Binding>) -> bool {
    matches!(
        binding,
        Some(Binding::Location {
            interpolation: Some(Interpolation::Linear),
            ..
        })
    )
}

fn perspective(binding: &mut Option<Binding>) {
    if let Some(Binding::Location { interpolation, .. }) = binding
        && *interpolation == Some(Interpolation::Linear)
    {
        *interpolation = Some(Interpolation::Perspective);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_varyings_become_perspective_ones_in_both_stages() {
        let mut module = naga::front::wgsl::parse_str(
            "struct V { @builtin(position) p: vec4<f32>, @location(0) @interpolate(linear) a: f32 }
             @vertex fn vs() -> V { return V(vec4<f32>(), 1.0); }
             @fragment fn fs(@location(0) @interpolate(linear) a: f32) -> @location(0) vec4<f32> {
                 return vec4<f32>(a);
             }",
        )
        .expect("test shader");
        interpolate_with_perspective(&mut module);
        let members = module.types.iter().flat_map(|(_, ty)| match &ty.inner {
            TypeInner::Struct { members, .. } => members.iter().map(|m| &m.binding).collect(),
            _ => Vec::new(),
        });
        let arguments = module
            .entry_points
            .iter()
            .flat_map(|entry| entry.function.arguments.iter().map(|a| &a.binding));
        assert!(members.chain(arguments).all(|binding| !linear(binding)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .expect("rewritten module");
    }
}
