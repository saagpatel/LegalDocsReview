//! Ten synthetic contracts for the quote checks. Every name and number is made up.
//! A contract is a list of (clause type, text). `layout` turns it into PDF-style pages the way
//! a real PDF scrambles them: wrapped lines, hyphens at line ends, sentences that run over a
//! page break.

pub struct Synth {
    pub kind: &'static str,
    pub clauses: Vec<(String, String)>,
}

fn pick<'a>(seed: usize, items: &[&'a str]) -> &'a str {
    items[seed % items.len()]
}

fn lease(seed: usize) -> Vec<(String, String)> {
    let rent = 900 + seed * 137;
    let day = 1 + seed % 9;
    let late = 3 + seed % 6;
    let street = pick(seed, &["Harbor Lane", "Quarry Street", "Mill Road", "Juniper Court", "Signal Avenue"]);
    let law = pick(seed, &["Exampleland", "Northmark", "Westvale", "Eastholm", "Southreach"]);
    vec![
        ("premises_description".into(), format!("The Landlord leases to the Tenant the ground floor unit at {} {}, including one storage room and two parking spaces.", 10 + seed * 3, street)),
        ("rent_and_payment".into(), format!("The Tenant shall pay monthly rent of ${rent}.00 on or before the {day}th day of each month, without deduction or set-off. A late charge of {late} percent applies to any payment more than {} days overdue.", 5 + seed % 4)),
        ("security_deposit".into(), format!("The security deposit is ${} and shall be returned within {} days after the term ends, less any amount owed for damage beyond reasonable wear.", rent * 2, 20 + seed % 15)),
        ("lease_term".into(), format!("The term is {} months beginning on the first day of {} {} and ending on the last day of the final month.", 12 + 6 * (seed % 4), pick(seed, &["March", "May", "July", "September", "November"]), 2027 + seed % 3)),
        ("maintenance_and_repairs".into(), "The Tenant shall keep the premises clean and in good condition and shall report any leak, pest or damage within two business days. The Landlord shall maintain the roof, the structure and the shared systems.".into()),
        ("use_restrictions".into(), format!("The Tenant shall not keep animals on the premises, shall not run a business that needs a customer entrance, and shall not hold gatherings of more than {} people.", 8 + seed % 7)),
        ("insurance_requirements".into(), format!("The Tenant shall carry liability insurance of at least ${},000 and shall give the Landlord a copy of the policy before moving in.", 100 + seed * 25)),
        ("termination_and_renewal".into(), format!("Either party may end this Lease at the close of the term by giving {} days written notice. If no notice is given the Lease continues month to month.", 30 + 15 * (seed % 3))),
        ("default_and_remedies".into(), format!("If the Tenant is more than {} days late with any payment, the Landlord may end this Lease on written notice and recover the unpaid rent. The Landlord shall not be required to accept partial payment.", 10 + seed % 5)),
        ("governing_law".into(), format!("This Lease is governed by the laws of {law}, and any dispute shall be heard in the courts of {law}.")),
    ]
}

fn service(seed: usize) -> Vec<(String, String)> {
    let fee = 4000 + seed * 310;
    let law = pick(seed, &["Exampleland", "Northmark", "Westvale"]);
    vec![
        ("scope_of_services".into(), format!("The Provider shall deliver {} monthly reports and one onsite review each quarter, as described in the attached schedule.", 2 + seed % 4)),
        ("payment_terms".into(), format!("The Client shall pay ${fee}.00 each month within {} days of receiving an invoice. Overdue amounts carry interest of {} percent a year.", 20 + seed % 20, 4 + seed % 5)),
        ("term_and_termination".into(), format!("This Agreement runs for {} months. Either party may end it for convenience on {} days written notice, and for cause if the other party does not fix a breach within {} days.", 12 + 6 * (seed % 3), 45 + 15 * (seed % 3), 15 + seed % 10)),
        ("indemnification".into(), "The Provider shall indemnify the Client against third party claims caused by the Provider's negligence, but shall not be liable for claims caused by the Client's own instructions.".into()),
        ("limitation_of_liability".into(), format!("Neither party shall be liable for indirect damages. The total liability of the Provider shall not exceed the fees paid in the {} months before the claim.", 6 + 6 * (seed % 2))),
        ("intellectual_property".into(), "All work product created for the Client belongs to the Client once paid for. The Provider keeps its tools and methods that existed before this Agreement.".into()),
        ("confidentiality".into(), format!("Each party shall keep the other party's non-public information confidential for {} years after this Agreement ends and shall use it only to perform this Agreement.", 2 + seed % 4)),
        ("warranties".into(), "The Provider warrants that the services will be performed with reasonable care and skill. No other warranty is given, express or implied.".into()),
        ("force_majeure".into(), "Neither party is responsible for delay caused by events beyond its control, including storms, fire and failure of public utilities, if it gives prompt notice.".into()),
        ("governing_law".into(), format!("This Agreement is governed by the laws of {law}.")),
        ("dispute_resolution".into(), format!("The parties shall first try to settle a dispute by talks between senior managers for {} days, and then by mediation before any court case.", 20 + seed % 10)),
    ]
}

fn nda(seed: usize) -> Vec<(String, String)> {
    let years = 2 + seed % 4;
    let law = pick(seed, &["Exampleland", "Northmark", "Eastholm"]);
    vec![
        ("definition_of_confidential_info".into(), "Confidential Information means any non-public business, technical or financial information that one party gives to the other, in any form, and that is marked or would be understood to be confidential.".into()),
        ("obligations_of_receiving_party".into(), "The Receiving Party shall use the Confidential Information only for the stated purpose, shall not share it with anyone who does not need it, and shall protect it with at least reasonable care.".into()),
        ("exclusions".into(), "Confidential Information does not include information that is public through no fault of the Receiving Party, was known to it before disclosure, or was developed on its own without use of the Confidential Information.".into()),
        ("term_and_duration".into(), format!("The duty of confidence lasts {years} years from the date of the last disclosure.")),
        ("return_of_materials".into(), format!("On request the Receiving Party shall return or destroy all Confidential Information within {} days and confirm this in writing.", 10 + seed % 10)),
        ("remedies".into(), "The Disclosing Party may ask a court for an order to stop a breach, in addition to any other remedy, and the Receiving Party shall not oppose a request for such an order on the ground that money would be enough.".into()),
        ("non_solicitation".into(), format!("For {} months neither party shall hire an employee of the other who worked on the stated purpose, except through a public job advertisement.", 6 + 6 * (seed % 3))),
        ("governing_law".into(), format!("This Agreement is governed by the laws of {law}.")),
        ("dispute_resolution".into(), "Any dispute shall be settled by one arbitrator chosen by both parties, and the decision shall be final.".into()),
    ]
}

/// Ten contracts: four leases, three service agreements, three NDAs.
pub fn ten() -> Vec<Synth> {
    let mut out = Vec::new();
    for s in 0..4 {
        out.push(Synth { kind: "lease", clauses: lease(s) });
    }
    for s in 0..3 {
        out.push(Synth { kind: "service_agreement", clauses: service(s + 1) });
    }
    for s in 0..3 {
        out.push(Synth { kind: "nda", clauses: nda(s + 2) });
    }
    out
}

/// Wrap `text` to `width`, breaking long words with a hyphen at a line end on every third line.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for word in text.split_whitespace() {
        if cur.len() + 1 + word.len() <= width {
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(word);
            continue;
        }
        let room = width.saturating_sub(cur.len() + 1);
        if word.len() > 9 && room >= 4 && lines.len().is_multiple_of(3) && word.chars().all(|c| c.is_ascii_alphabetic()) {
            let cut = room.min(word.len() - 3);
            if !cur.is_empty() {
                cur.push(' ');
            }
            cur.push_str(&word[..cut]);
            cur.push('-');
            lines.push(std::mem::take(&mut cur));
            cur.push_str(&word[cut..]);
        } else {
            lines.push(std::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

/// Lay a contract out as pages of lines. Headings are numbered; a page holds `per_page` lines,
/// so sentences run across page breaks.
pub fn layout(c: &Synth, width: usize, per_page: usize) -> Vec<Vec<String>> {
    let mut all: Vec<String> = vec![format!("SYNTHETIC {} AGREEMENT", c.kind.to_uppercase().replace('_', " "))];
    for (i, (_, text)) in c.clauses.iter().enumerate() {
        all.push(format!("Section {}.", i + 1));
        all.extend(wrap(text, width));
    }
    all.chunks(per_page).map(|c| c.to_vec()).collect()
}
