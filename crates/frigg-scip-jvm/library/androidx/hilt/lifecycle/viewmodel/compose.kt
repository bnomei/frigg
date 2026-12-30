package androidx.hilt.lifecycle.viewmodel.compose

import androidx.lifecycle.ViewModel
import androidx.lifecycle.ViewModelStoreOwner

fun <VM : ViewModel, VMF> hiltViewModel(
    viewModelStoreOwner: ViewModelStoreOwner = null!!,
    key: String? = null,
    creationCallback: (VMF) -> VM
): VM
