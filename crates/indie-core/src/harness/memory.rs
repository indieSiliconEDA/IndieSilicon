use std::collections::BTreeSet;

use super::MemoryNote;

// Local vocabulary uses phrases for domain-specific meanings. For example, SPI by
// itself also appears in bus timing and arbitration bugs unrelated to detection.
const CONCEPTS: &[(&[&str], &[&str])] = &[
    (
        &[
            "detector",
            "detection",
            "autodetection",
            "autodetect",
            "classifier",
            "phase vote",
        ],
        &[
            "detector",
            "detection",
            "autodetection",
            "autodetect",
            "classifier",
            "phase vote",
            "phase voting",
            "mode hint",
            "baud classification",
        ],
    ),
    (
        &["fanout", "fan out"],
        &["fanout", "fan out", "load count", "antenna loads"],
    ),
    (
        &["regression", "regressions"],
        &[
            "regression",
            "regressions",
            "negative controls",
            "mutation testing",
        ],
    ),
];

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

fn normalized(text: &str) -> String {
    format!(" {} ", words(text).collect::<Vec<_>>().join(" "))
}

fn phrase(text: &str, term: &str) -> bool {
    text.contains(&format!(" {term} "))
}

pub(super) fn score(query: &str, note: &MemoryNote) -> Option<usize> {
    let body = note.text.to_lowercase();
    let normalized_body = normalized(&body);
    let normalized_query = normalized(query);
    let exact = query == note.id.to_lowercase()
        || (!normalized_query.trim().is_empty() && normalized_body.contains(&normalized_query));
    let matched = words(query)
        .filter(|word| {
            !matches!(
                *word,
                "a" | "an"
                    | "the"
                    | "about"
                    | "with"
                    | "for"
                    | "and"
                    | "or"
                    | "in"
                    | "on"
                    | "of"
                    | "bugs"
                    | "issues"
                    | "find"
                    | "search"
            )
        })
        .filter(|word| phrase(&normalized_body, word))
        .collect::<BTreeSet<_>>()
        .len();
    let concepts = CONCEPTS
        .iter()
        .filter(|(terms, related)| {
            terms.iter().any(|term| phrase(&normalized_query, term))
                && related.iter().any(|term| phrase(&normalized_body, term))
        })
        .count();
    let score = 100 * usize::from(exact) + 10 * matched + 4 * concepts;
    (score > 0).then_some(score)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detector_matches_classification_and_phase_votes_with_literal_ranked_first() {
        let note = |text: &str| MemoryNote {
            id: "BUG-001".into(),
            source: "history".into(),
            line: 1,
            text: text.into(),
        };
        let scores = [
            "SPI detector starts sampling before it settles",
            "The phase vote depends on coincident filtered edges",
            "The UART classifier abstained on an unseen payload",
            "SPI transfers failed under shared fetch contention",
            "A photodetector changed value",
        ]
        .map(|text| score("detector", &note(text)));
        assert!(scores[0] > scores[1] && scores[1].is_some() && scores[2].is_some());
        assert_eq!(scores[3..], [None, None]);
        assert!(
            score(
                "baud classifier",
                &note("classifier abstained at this baud")
            )
            .is_some()
        );
    }
}
