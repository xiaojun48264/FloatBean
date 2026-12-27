//! Evidence records used by R3/R4 desktop, privacy, performance and release gates.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceStatus {
    Passed,
    Failed,
    Blocked,
    NotRun,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceRecord {
    pub case_id: String,
    pub status: EvidenceStatus,
    pub evidence: String,
    pub first_result: Option<String>,
    pub retest_result: Option<String>,
}

impl EvidenceRecord {
    pub fn new(
        case_id: impl Into<String>,
        status: EvidenceStatus,
        evidence: impl Into<String>,
    ) -> Self {
        Self {
            case_id: case_id.into(),
            status,
            evidence: evidence.into(),
            first_result: None,
            retest_result: None,
        }
    }

    pub fn with_first_result(mut self, result: impl Into<String>) -> Self {
        self.first_result = Some(result.into());
        self
    }

    pub fn with_retest_result(mut self, result: impl Into<String>) -> Self {
        self.retest_result = Some(result.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptanceReport {
    pub version: String,
    pub environment: String,
    records: Vec<EvidenceRecord>,
    p0_blockers: Vec<String>,
}

impl AcceptanceReport {
    pub fn new(version: impl Into<String>, environment: impl Into<String>) -> Self {
        Self {
            version: version.into(),
            environment: environment.into(),
            records: Vec::new(),
            p0_blockers: Vec::new(),
        }
    }

    pub fn record(&mut self, record: EvidenceRecord) {
        if let Some(existing) = self
            .records
            .iter_mut()
            .find(|item| item.case_id == record.case_id)
        {
            let first_result = existing
                .first_result
                .clone()
                .or(record.first_result.clone());
            *existing = record;
            existing.first_result = first_result;
            return;
        }
        self.records.push(record);
    }

    pub fn add_p0_blocker(&mut self, blocker: impl Into<String>) {
        let blocker = blocker.into();
        if !self.p0_blockers.contains(&blocker) {
            self.p0_blockers.push(blocker);
        }
    }

    pub fn records(&self) -> &[EvidenceRecord] {
        &self.records
    }

    pub fn p0_blockers(&self) -> &[String] {
        &self.p0_blockers
    }

    pub fn unresolved_p0(&self) -> bool {
        !self.p0_blockers.is_empty()
    }

    pub fn complete_or_blocked(&self, expected_cases: &[&str]) -> bool {
        expected_cases.iter().all(|case_id| {
            self.records.iter().any(|record| {
                record.case_id == *case_id
                    && matches!(
                        record.status,
                        EvidenceStatus::Passed | EvidenceStatus::Blocked
                    )
            })
        })
    }
}
