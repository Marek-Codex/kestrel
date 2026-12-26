// Drop-in Unity MonoBehaviour / Warudo helper reading Kestrel shared memory at 60 Hz.
// Copy kestrel.dll into Assets/Plugins/x86_64/ and bindings/csharp/Kestrel.cs into Assets/Scripts/.

#if UNITY_5_3_OR_NEWER
using UnityEngine;
using PlexusForge.Kestrel;

public sealed class UnityWarudoReceiver : MonoBehaviour
{
    [Header("Avatar Targets")]
    public Transform HeadBone;
    public SkinnedMeshRenderer FaceRenderer;
    public string ChannelName = null;

    private KestrelSubscriber _subscriber;
    private KestrelFrame _frame;
    private int[] _blendshapeMap;

    private void Start()
    {
        _subscriber = new KestrelSubscriber(string.IsNullOrEmpty(ChannelName) ? null : ChannelName);
        _frame = KestrelFrame.Create();

        if (FaceRenderer != null && FaceRenderer.sharedMesh != null)
        {
            _blendshapeMap = new int[52];
            for (uint i = 0; i < 52; i++)
            {
                string name = KestrelRuntime.ArKitName(i);
                _blendshapeMap[i] = FaceRenderer.sharedMesh.GetBlendShapeIndex(name);
            }
        }
    }

    private void LateUpdate()
    {
        if (_subscriber == null) return;
        if (_subscriber.Poll(ref _frame) != PollStatus.Updated) return;

        if (HeadBone != null)
        {
            HeadBone.localRotation = new Quaternion(
                _frame.HeadQuat[0], _frame.HeadQuat[1], _frame.HeadQuat[2], _frame.HeadQuat[3]
            );
        }

        if (FaceRenderer != null && _blendshapeMap != null)
        {
            for (int i = 0; i < 52; i++)
            {
                int idx = _blendshapeMap[i];
                if (idx >= 0)
                {
                    FaceRenderer.SetBlendShapeWeight(idx, Mathf.Clamp01(_frame.ArKit[i]) * 100f);
                }
            }
        }
    }

    private void OnDestroy()
    {
        _subscriber?.Dispose();
        _subscriber = null;
    }
}
#endif
