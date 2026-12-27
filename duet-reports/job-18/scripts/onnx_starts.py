import sys,time
import onnxruntime as o, numpy as np
print(o.__version__, o.get_build_info()[:80])
s=o.SessionOptions(); s.intra_op_num_threads=1; s.inter_op_num_threads=1
t=time.time(); m=o.InferenceSession(sys.argv[1],s,providers=['CPUExecutionProvider']); print('loaded',round(time.time()-t,1))
i=m.get_inputs()[0]; x=np.zeros((1,3,48,160),'float32'); r=m.run(None,{i.name:x}); print('ran',r[0].shape,round(time.time()-t,1))
