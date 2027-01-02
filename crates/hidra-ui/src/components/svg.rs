pub fn hue_gradient_svg() -> Vec<u8> {
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 360 12" preserveAspectRatio="none">
  <defs>
    <linearGradient id="hue" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#FF0000"/>
      <stop offset="16.6%" stop-color="#FFFF00"/>
      <stop offset="33.3%" stop-color="#00FF00"/>
      <stop offset="50%" stop-color="#00FFFF"/>
      <stop offset="66.6%" stop-color="#0000FF"/>
      <stop offset="83.3%" stop-color="#FF00FF"/>
      <stop offset="100%" stop-color="#FF0000"/>
    </linearGradient>
  </defs>
  <rect width="360" height="12" rx="6" fill="url(#hue)"/>
</svg>"##
        .to_vec()
}

pub fn saturation_gradient_svg(pure_hue_hex: &str) -> Vec<u8> {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 12" preserveAspectRatio="none">
  <defs>
    <linearGradient id="sat" x1="0%" y1="0%" x2="100%" y2="0%">
      <stop offset="0%" stop-color="#F0F5F3"/>
      <stop offset="100%" stop-color="{pure_hue_hex}"/>
    </linearGradient>
  </defs>
  <rect width="200" height="12" rx="6" fill="url(#sat)"/>
</svg>"##
    )
    .into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hue_gradient_svg_contains_expected_stops() {
        let bytes = hue_gradient_svg();
        let svg = std::str::from_utf8(&bytes).expect("hue SVG should be valid UTF-8");
        assert!(svg.contains("<svg"));
        for stop in [
            "#FF0000", "#FFFF00", "#00FF00", "#00FFFF", "#0000FF", "#FF00FF",
        ] {
            assert!(
                svg.contains(stop),
                "missing stop {stop} in hue gradient SVG"
            );
        }
    }

    #[test]
    fn test_saturation_gradient_svg_contains_base_and_hue_stops() {
        let bytes = saturation_gradient_svg("#10B981");
        let svg = std::str::from_utf8(&bytes).expect("saturation SVG should be valid UTF-8");
        assert!(svg.contains("<svg"));
        assert!(svg.contains("#F0F5F3"));
        assert!(svg.contains("#10B981"));
    }
}
