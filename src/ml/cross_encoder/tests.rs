use super::candle::pack_padded_batch;
use super::onnx::{extract_logits, infer_is_multilingual};
use candle_core::{Device, Module, Tensor};

#[test]
fn test_pack_padded_batch_pads_shorter_sequences_with_zeros() {
    let device = Device::Cpu;
    let ids0 = [101u32, 200, 102];
    let mask0 = [1u32, 1, 1];
    let types0 = [0u32, 0, 1];

    let ids1 = [101u32, 300, 301, 302, 102];
    let mask1 = [1u32, 1, 1, 1, 1];
    let types1 = [0u32, 0, 1, 1, 1];

    let (ids, mask, types) = pack_padded_batch(
        &[(&ids0, &mask0, &types0), (&ids1, &mask1, &types1)],
        &device,
    )
    .unwrap();

    assert_eq!(ids.dims(), &[2, 5]);
    assert_eq!(mask.dims(), &[2, 5]);
    assert_eq!(types.dims(), &[2, 5]);

    assert_eq!(
        ids.to_vec2::<u32>().unwrap(),
        vec![vec![101, 200, 102, 0, 0], vec![101, 300, 301, 302, 102]]
    );
    assert_eq!(
        mask.to_vec2::<u32>().unwrap(),
        vec![vec![1, 1, 1, 0, 0], vec![1, 1, 1, 1, 1]]
    );
    assert_eq!(
        types.to_vec2::<u32>().unwrap(),
        vec![vec![0, 0, 1, 0, 0], vec![0, 0, 1, 1, 1]]
    );
}

#[test]
fn test_pack_padded_batch_rejects_empty_and_zero_max_len() {
    let device = Device::Cpu;
    assert!(pack_padded_batch(&[], &device).is_err());

    let empty: [u32; 0] = [];
    assert!(pack_padded_batch(&[(&empty, &empty, &empty)], &device).is_err());
}

#[test]
fn test_batched_classifier_projection_outputs_batch_scores() {
    let device = Device::Cpu;
    let weight = Tensor::from_vec(vec![1.0f32, -0.5, 0.25, 0.0], (1, 4), &device).unwrap();
    let bias = Tensor::from_vec(vec![0.5f32], (1,), &device).unwrap();
    let classifier = candle_nn::Linear::new(weight, Some(bias));

    let cls_batch = Tensor::from_vec(
        vec![
            1.0f32, 2.0, 4.0, 9.0, // 1.0 - 1.0 + 1.0 + 0.5 = 1.5
            2.0, 0.0, 0.0, 1.0,    // 2.0 + 0.5 = 2.5
            0.0, 2.0, 0.0, 0.0,    // -1.0 + 0.5 = -0.5
        ],
        (3, 4),
        &device,
    )
    .unwrap();
    let logits = classifier.forward(&cls_batch).unwrap();
    let scores = logits
        .narrow(1, 0, 1)
        .unwrap()
        .squeeze(1)
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    assert_eq!(scores.len(), 3);
    assert!((scores[0] - 1.5).abs() < 1e-5);
    assert!((scores[1] - 2.5).abs() < 1e-5);
    assert!((scores[2] - (-0.5)).abs() < 1e-5);

    let cls_single = cls_batch.narrow(0, 0, 1).unwrap();
    let single_scores = classifier
        .forward(&cls_single)
        .unwrap()
        .narrow(1, 0, 1)
        .unwrap()
        .squeeze(1)
        .unwrap()
        .to_vec1::<f32>()
        .unwrap();
    assert_eq!(single_scores.len(), 1);
    assert!((single_scores[0] - 1.5).abs() < 1e-5);
}

#[test]
fn test_extract_logits_supports_1d_and_2d_with_bounds_checks() {
    assert_eq!(extract_logits(&[], &[], 0).unwrap(), Vec::<f32>::new());
    assert_eq!(extract_logits(&[2], &[1.2, -0.4], 2).unwrap(), vec![1.2, -0.4]);
    assert_eq!(extract_logits(&[2, 1], &[0.5, 2.5], 2).unwrap(), vec![0.5, 2.5]);
    assert_eq!(
        extract_logits(&[2, 2], &[-1.0, 3.0, 0.2, 0.8], 2).unwrap(),
        vec![3.0, 0.8]
    );

    assert!(extract_logits(&[1], &[0.5], 2).is_err());
    assert!(extract_logits(&[2, 1], &[0.5], 2).is_err());
    assert!(extract_logits(&[2, 3], &[0.0; 6], 2).is_err());
    assert!(extract_logits(&[1, 1, 1], &[0.0], 1).is_err());
}

#[test]
fn test_infer_is_multilingual() {
    assert!(!infer_is_multilingual("ms-marco-MiniLM-L-6-v2/onnx/model_quint8_avx2.onnx"));
    assert!(infer_is_multilingual("cross-encoder/mmarco-mMiniLMv2-L12-H384-v1/model_quantized.onnx"));
    assert!(infer_is_multilingual("bge-reranker-v2-m3/model_int8.onnx"));
}

#[test]
fn test_pooler_tanh_before_classifier_projection() {
    let device = Device::Cpu;
    let pool_w = Tensor::from_vec(vec![2.0f32, 0.0, 0.0, 2.0], (2, 2), &device).unwrap();
    let pool_b = Tensor::from_vec(vec![0.0f32, 0.0], (2,), &device).unwrap();
    let pooler = candle_nn::Linear::new(pool_w, Some(pool_b));

    let cls_w = Tensor::from_vec(vec![3.0f32, -1.0], (1, 2), &device).unwrap();
    let cls_b = Tensor::from_vec(vec![0.5f32], (1,), &device).unwrap();
    let classifier = candle_nn::Linear::new(cls_w, Some(cls_b));

    let cls = Tensor::from_vec(vec![1.0f32, 0.0], (1, 2), &device).unwrap();
    let pooled = pooler.forward(&cls).unwrap().tanh().unwrap();
    let logits = classifier.forward(&pooled).unwrap();
    let val = logits.narrow(1, 0, 1).unwrap().squeeze(1).unwrap().to_vec1::<f32>().unwrap()[0];
    let expected = 3.0f32 * (2.0f32).tanh() + 0.5f32;
    assert!((val - expected).abs() < 1e-4, "got {}, expected {}", val, expected);
}
