//! Synthetic contracts. Every sentence is made up for these tests.

const FILLER: &[&str] = &[
    "The parties agree that notices under this Lease must be sent in writing to the address on the cover page.",
    "No waiver of any term is effective unless it is signed by the party giving the waiver.",
    "The Tenant shall return the premises in the condition received, reasonable wear excepted.",
    "Common areas are open between 7 am and 9 pm on business days unless the Landlord posts a change.",
    "Each party shall keep its own records of payments made under this Lease for at least four years.",
    "Charges for shared utilities are split by floor area and billed on the first day of each quarter.",
    "If any part of this Lease is held unenforceable, the rest stays in force.",
    "The Landlord shall give the Tenant a copy of the building rules and any later change to them.",
    "Signs, awnings and window coverings need the Landlord's written approval before they are installed.",
    "The Tenant shall allow the Landlord to show the premises to buyers on reasonable notice.",
    "Deliveries use the rear entrance. Vehicles may not block the loading bay for more than twenty minutes.",
    "The Tenant shall report any leak, pest or damage within two business days of finding it.",
];

/// A synthetic lease of `pages` pages, about 2.4 KB each, as lines per page. `planted` maps a
/// zero-based page index to a sentence that must appear on that page.
pub fn lease_lines(pages: usize, planted: &[(usize, &str)]) -> Vec<Vec<String>> {
    (0..pages)
        .map(|p| {
            let mut lines = vec![format!("Example Lease Agreement - page {} of {}", p + 1, pages)];
            for i in 0..26 {
                let base = FILLER[(p * 7 + i * 5) % FILLER.len()];
                lines.push(format!("{}.{} {}", p + 1, i + 1, base));
            }
            for (at, sentence) in planted {
                if *at == p {
                    lines.insert(8, format!("{}.{} {}", p + 1, 99, sentence));
                }
            }
            lines
        })
        .collect()
}

pub const PLANT_FIRST: &str = "The security deposit is 7,319 dollars, held in a separate account named Harbor Reserve.";
pub const PLANT_MIDDLE: &str = "The Tenant shall keep the rooftop beacon lit between 6 pm and 11 pm on every Thursday.";
pub const PLANT_LAST: &str = "This Lease is governed by the laws of the State of Nowhere and any dispute goes to the court at Marble Falls.";
