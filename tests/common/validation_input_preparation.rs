//! Consume pages already read by existing fixtures; no duplicate SQL or upstream setup.
use dx::{
    application::{
        error::Result,
        validation_dependencies::ValidationDependencySource,
        validation_evaluation_pages::{ValidationEvaluationPage, ValidationEvaluationScan},
        validation_evaluation_source::ValidationEvaluationSource,
        validation_input_document::{ValidationStoredInputBody, ValidationStoredInputPage},
        validation_input_preparation::{
            PreparedValidationInputPage, PreparedValidationInputScan, ValidationInputPreparation,
        },
        validation_input_reads::{VerifiedValidationInputPage, VerifiedValidationInputs},
    },
    domain::{error::DomainError, validation_rules::ValidationRules},
};
use std::sync::atomic::{AtomicUsize, Ordering};
type Check<'a> = &'a (dyn Fn() -> Result<()> + Sync);

pub(super) struct Checks<'s, 'a> {
    inputs: &'s VerifiedValidationInputs,
    source: &'s ValidationEvaluationSource<'a>,
    dependencies: &'s ValidationDependencySource<'a>,
    prepared: ValidationInputPreparation<'s, 'a>,
    repeated: ValidationInputPreparation<'s, 'a>,
    reserved: usize,
    workspace: usize,
}
impl<'s, 'a> Checks<'s, 'a> {
    pub(super) fn new(
        inputs: &'s VerifiedValidationInputs,
        source: &'s ValidationEvaluationSource<'a>,
        dependencies: &'s ValidationDependencySource<'a>,
        reserved: usize,
        check: Check<'_>,
    ) -> Self {
        let prepared =
            ValidationInputPreparation::new(inputs, source, dependencies, reserved, check).unwrap();
        let repeated =
            ValidationInputPreparation::new(inputs, source, dependencies, reserved, check).unwrap();
        let workspace = prepared.retained_bytes() * 3 + 32768;
        let result = Self {
            inputs,
            source,
            dependencies,
            prepared,
            repeated,
            reserved,
            workspace,
        };
        if !source.view().plan.input_pages().is_empty() {
            assert_eq!(
                result
                    .make(check)
                    .finish(workspace, check)
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
        }
        result
    }
    fn make(&self, check: Check<'_>) -> ValidationInputPreparation<'s, 'a> {
        ValidationInputPreparation::new(
            self.inputs,
            self.source,
            self.dependencies,
            self.reserved,
            check,
        )
        .unwrap()
    }
    pub(super) fn workspace(&self) -> usize {
        self.workspace
    }
    pub(super) fn accept(
        &mut self,
        raw: &VerifiedValidationInputPage,
        expected: &ValidationEvaluationPage,
        reserved: usize,
        check: Check<'_>,
    ) -> PreparedValidationInputPage {
        let ordinal = expected.ordinal();
        let workspace = self.workspace + reserved + serde_json::to_vec(expected).unwrap().len() * 2;
        if ordinal > 0 {
            // Reuse this physical page to prove a fresh scan cannot skip its prefix.
            let mut fresh = self.make(check);
            assert_eq!(
                fresh.accept(raw, workspace, check).unwrap_err().code(),
                "context_conflict"
            );
            assert_eq!(fresh.accepted_pages(), 0);
        } else {
            assert_eq!(
                self.prepared
                    .accept(raw, ValidationRules::baseline().maximum_frozen_bytes, check)
                    .unwrap_err()
                    .code(),
                "capacity_exceeded"
            );
            assert_eq!(self.prepared.accepted_pages(), 0);
            let calls = AtomicUsize::new(0);
            let count_check = || {
                calls.fetch_add(1, Ordering::SeqCst);
                check()
            };
            let mut trial = self.make(check);
            let page = trial.accept(raw, workspace, &count_check).unwrap();
            let count = calls.load(Ordering::SeqCst);
            assert!(count > raw.prediction().prediction.samples().len());
            drop(page);
            drop(trial);
            // Fail after dependency verification/envelope construction, before prefix commit.
            calls.store(0, Ordering::SeqCst);
            let cancel = || {
                let next = calls.fetch_add(1, Ordering::SeqCst) + 1;
                if next == count {
                    Err(DomainError::new("cancelled", "synthetic_freeze", "last check").into())
                } else {
                    check()
                }
            };
            assert_eq!(
                self.prepared
                    .accept(raw, workspace, &cancel)
                    .unwrap_err()
                    .code(),
                "cancelled"
            );
            assert_eq!(calls.load(Ordering::SeqCst), count);
            assert_eq!(self.prepared.accepted_pages(), 0);
        }
        let page = self.prepared.accept(raw, workspace, check).unwrap();
        assert_eq!(
            serde_json::to_value(page.evaluation()).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert_eq!(page.protocol_id(), self.inputs.registration().job().id);
        assert_eq!(page.source_index(), self.inputs.source_index());
        assert_eq!(page.first_sample(), expected.rows()[0].original().ordinal);
        assert_eq!(
            page.evaluation().rows().len(),
            raw.prediction().prediction.samples().len()
        );
        assert_eq!(self.prepared.accepted_pages(), ordinal + 1);
        let duplicate = self
            .prepared
            .accept(raw, workspace + page.retained_bytes(), check)
            .unwrap_err();
        assert_eq!(duplicate.code(), "context_conflict");
        assert_eq!(self.prepared.accepted_pages(), ordinal + 1);
        let content = serde_json::to_string(&page).unwrap();
        let held = workspace + page.retained_bytes();
        if ordinal == 0 {
            let mut corrupt = serde_json::to_value(&page).unwrap();
            corrupt["evaluation"]["rows"][0]["original"]["ordinal"] = serde_json::json!(1);
            assert_eq!(corrupt["content_hash"], page.content_hash());
            let corrupt_text = serde_json::to_string(&corrupt).unwrap();
            drop(corrupt);
            assert_eq!(
                self.repeated
                    .accept_saved(
                        raw,
                        &stored_page(
                            self.inputs,
                            self.source.view().context.job_id,
                            &page,
                            &corrupt_text
                        ),
                        held + content.capacity(),
                        check
                    )
                    .unwrap_err()
                    .code(),
                "context_conflict"
            );
            assert_eq!(self.repeated.accepted_pages(), 0);
        }
        let calls = AtomicUsize::new(0);
        let same = self
            .repeated
            .accept_saved(
                raw,
                &stored_page(
                    self.inputs,
                    self.source.view().context.job_id,
                    &page,
                    &content,
                ),
                held,
                &|| {
                    calls.fetch_add(1, Ordering::SeqCst);
                    check()
                },
            )
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&page).unwrap(),
            serde_json::to_vec(&same).unwrap()
        );
        drop(same);
        if ordinal == 0 {
            let total = calls.load(Ordering::SeqCst);
            calls.store(0, Ordering::SeqCst);
            let mut fresh = self.make(check);
            assert_eq!(
                fresh
                    .accept_saved(
                        raw,
                        &stored_page(
                            self.inputs,
                            self.source.view().context.job_id,
                            &page,
                            &content
                        ),
                        held,
                        &|| {
                            if calls.fetch_add(1, Ordering::SeqCst) + 1 == total {
                                Err(DomainError::new(
                                    "cancelled",
                                    "synthetic_saved_input",
                                    "last check",
                                )
                                .into())
                            } else {
                                check()
                            }
                        }
                    )
                    .unwrap_err()
                    .code(),
                "cancelled"
            );
            assert_eq!(calls.load(Ordering::SeqCst), total);
            assert_eq!(fresh.accepted_pages(), 0);
        }
        page
    }
    pub(super) fn finish(
        self,
        expected: &ValidationEvaluationScan,
        reserved: usize,
        check: Check<'_>,
    ) -> PreparedValidationInputScan {
        let complete = self
            .prepared
            .finish(self.workspace + reserved, check)
            .unwrap();
        let same = self
            .repeated
            .finish(self.workspace + reserved, check)
            .unwrap();
        assert_eq!(
            serde_json::to_value(complete.scan()).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
        assert_eq!(
            serde_json::to_vec(&complete).unwrap(),
            serde_json::to_vec(&same).unwrap()
        );
        drop(same);
        let content = serde_json::to_string_pretty(&complete).unwrap();
        complete
            .verify_saved(
                &ValidationStoredInputBody {
                    protocol_id: self.inputs.registration().job().id,
                    source_index: self.inputs.source_index(),
                    content_hash: complete.content_hash(),
                    canonical_bytes: content_len(&complete),
                    content: &content,
                },
                self.inputs.retained_bytes()
                    + self.source.retained_bytes()
                    + self.dependencies.retained_bytes()
                    + self.reserved
                    + self.workspace
                    + reserved,
                check,
            )
            .unwrap();
        assert_eq!(
            complete.scan().original_counts(),
            &self.source.view().original.counts
        );
        assert_eq!(
            complete.scan().pages(),
            self.source.view().plan.input_pages().len()
        );
        assert_eq!(
            complete.scan().model_rows(),
            self.source.view().original.counts.registered * 7
        );
        assert_eq!(
            complete.scan().components(),
            self.source.view().original.counts.registered * 8
        );
        eprintln!(
            "frozen evaluation inputs: {} original rows/{} pages; old complete bodies, all components/denominators, order/retry/late cancellation and repeat identity preserved",
            expected.original_counts().registered,
            expected.pages()
        );
        complete
    }
}

fn content_len(value: &impl serde::Serialize) -> usize {
    serde_json::to_vec(value).unwrap().len()
}

fn stored_page<'a>(
    inputs: &VerifiedValidationInputs,
    comparison_job_id: uuid::Uuid,
    page: &'a PreparedValidationInputPage,
    content: &'a String,
) -> ValidationStoredInputPage<'a> {
    ValidationStoredInputPage {
        body: ValidationStoredInputBody {
            protocol_id: inputs.registration().job().id,
            source_index: inputs.source_index(),
            content_hash: page.content_hash(),
            canonical_bytes: content_len(page),
            content,
        },
        comparison_job_id,
        ordinal: page.evaluation().ordinal(),
        first_sample: page.first_sample(),
        sample_count: page.evaluation().rows().len(),
    }
}
