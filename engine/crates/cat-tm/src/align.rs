//! Monotonic sentence alignment for TM seeding (Gale-Church-lite).

/// Normalized similarity used as the alignment score: length ratio plus a
/// shared-number bonus (numbers in text are strong anchors between languages).
fn score(src: &str, tgt: &str) -> f64 {
    let sl = src.split_whitespace().count().max(1) as f64;
    let tl = tgt.split_whitespace().count().max(1) as f64;
    let ratio = sl.min(tl) / sl.max(tl); // 0..1, 1 = same length
    let nums_src: Vec<&str> = src
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect();
    let numbers_match = !nums_src.is_empty()
        && nums_src.iter().all(|n| tgt.contains(n));
    let digits_src = src.chars().filter(|c| c.is_ascii_digit()).count();
    let digits_tgt = tgt.chars().filter(|c| c.is_ascii_digit()).count();
    let number_bonus: f64 = if numbers_match && digits_src > 0 {
        0.5
    } else if digits_src == 0 && digits_tgt == 0 {
        0.1
    } else {
        -0.6 // mismatched digit counts are a strong negative signal
    };
    ratio + number_bonus
}

/// Best monotonic 1:1 alignment via DP. Returns index pairs (src_i, tgt_i).
/// Unmatched sentences on either side are skipped (garbage left as-is).
pub fn align_pairs(src: &[String], tgt: &[String]) -> Vec<(usize, usize)> {
    let n = src.len();
    let m = tgt.len();
    if n == 0 || m == 0 {
        return Vec::new();
    }
    // penalty for skip: the average pair score (keeps ratio of matches sane)
    let mut dp = vec![vec![f64::NEG_INFINITY; m + 1]; n + 1];
    let mut take = vec![vec![false; m + 1]; n + 1];
    dp[0][0] = 0.0;
    for i in 0..=n {
        for j in 0..=m {
            if dp[i][j] == f64::NEG_INFINITY {
                continue;
            }
            // skip source
            if i < n && dp[i + 1][j] < dp[i][j] {
                dp[i + 1][j] = dp[i][j];
                take[i + 1][j] = false;
            }
            // skip target
            if j < m && dp[i][j + 1] < dp[i][j] {
                dp[i][j + 1] = dp[i][j];
                take[i][j + 1] = false;
            }
            // pair
            if i < n && j < m {
                let s = score(&src[i], &tgt[j]);
                if dp[i][j] + s > dp[i + 1][j + 1] {
                    dp[i + 1][j + 1] = dp[i][j] + s;
                    take[i + 1][j + 1] = true;
                }
            }
        }
    }
    // backtrack
    let mut pairs = Vec::new();
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0 {
        if i > 0 && j > 0 && take[i][j] {
            pairs.push((i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if i > 0 && (j == 0 || dp[i - 1][j] >= dp[i][j - 1]) {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    pairs.reverse();
    pairs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligns_equal_length() {
        let src = vec!["Hello world.".into(), "Good morning.".into()];
        let tgt = vec!["Привет мир.".into(), "Доброе утро.".into()];
        let pairs = align_pairs(&src, &tgt);
        assert_eq!(pairs, vec![(0, 0), (1, 1)]);
    }

    #[test]
    fn skips_unmatched_and_anchors_numbers() {
        let src = vec![
            "Page 3 of 10.".into(),
            "Intro text long sentence here.".into(),
            "See page 7.".into(),
        ];
        let tgt = vec![
            "Страница 3 из 10.".into(),
            "Вводный абзац который не имеет пары вообще".into(),
            "Смотрите страницу 7.".into(),
        ];
        let pairs = align_pairs(&src, &tgt);
        assert!(pairs.contains(&(0, 0)), "3/10 must anchor first pair");
        assert!(pairs.contains(&(2, 2)), "7 must anchor last pair");
    }
}
